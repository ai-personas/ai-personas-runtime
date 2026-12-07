//! Continuing identities have a workspace independent of the selected task.
use super::super::design;
use super::*;
use eframe::egui::Stroke;

impl App {
    pub(super) fn persona_roster(&mut self, ctx: &egui::Context) {
        egui::SidePanel::left("persona-roster")
            .default_width(244.0)
            .width_range(190.0_f32..=360.0_f32)
            .frame(theme::panel(ctx))
            .show(ctx, |ui| {
                let p = theme::palette(ui);
                let people = self.persona_catalog();
                ui.horizontal(|ui| {
                    ui.label(design::display("Personas", 22.0_f32).color(p.text));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        design::pill_tag(ui, &people.len().to_string(), p.muted, true, false);
                    });
                });
                ui.add_space(4.0_f32);
                design::divider_h(ui);
                ui.add_space(6.0_f32);
                design::search_field(
                    ui,
                    &mut self.persona_filter,
                    "Find a persona…",
                    "persona-roster-filter",
                );
                ui.add_space(6.0_f32);
                let query = self.persona_filter.trim().to_lowercase();
                let mut shown = 0usize;
                let mut open_id: Option<String> = None;
                egui::ScrollArea::vertical()
                    .id_salt("persona-roster-list")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 5.0_f32;
                        for (id, label) in &people {
                            if !query.is_empty()
                                && !label.to_lowercase().contains(&query)
                                && !id.to_lowercase().contains(&query)
                            {
                                continue;
                            }
                            shown += 1;
                            let tasks = models_at(&self.view.inspection, "works")
                                .iter()
                                .filter(|work| {
                                    models_at(work, "participants")
                                        .iter()
                                        .any(|part| s(part, "persona") == id)
                                })
                                .count();
                            let scope = if tasks == 0 {
                                "No listed task participation".to_owned()
                            } else {
                                format!(
                                    "Participates in {}",
                                    counted(tasks as u64, "task", "tasks")
                                )
                            };
                            let selected = self.profile_persona.as_ref() == Some(id);
                            let hue = persona_hue(id);
                            let clicked = ui
                                .add_enabled_ui(!self.busy, |ui| {
                                    roster_persona_row(ui, id, label, &scope, hue, selected)
                                })
                                .inner;
                            if clicked {
                                open_id = Some(id.clone());
                            }
                        }
                        if shown == 0 {
                            let (title_text, detail_text) = if people.is_empty() {
                                (
                                    "No persona identities",
                                    "No persona identities are available in this inspection.",
                                )
                            } else {
                                ("No matching personas", "No personas match this search.")
                            };
                            design::state_card(
                                ui,
                                design::StateKind::Empty,
                                title_text,
                                detail_text,
                                |ui| {
                                    if !query.is_empty()
                                        && ui
                                            .small_button("Clear filter")
                                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                                            .clicked()
                                    {
                                        self.persona_filter.clear();
                                    }
                                },
                            );
                        }
                    });
                if let Some(id) = open_id {
                    self.open_profile(id);
                }
            });
    }

    pub(super) fn personas_workspace(&mut self, ui: &mut Ui) {
        if self.profile_persona.is_none() && !self.busy {
            let people = self.persona_catalog();
            let first = self
                .inspected_persona
                .as_ref()
                .filter(|id| people.contains_key(*id))
                .cloned()
                .or_else(|| people.keys().next().cloned());
            if let Some(persona) = first {
                self.open_profile(persona);
            }
        }
        egui::Frame::new().inner_margin(14).show(ui, |ui| {
            let p = theme::palette(ui);
            self.banner(ui);
            if self.profile_persona.is_none() {
                ui.label(design::caption("Continuing identities", p.muted));
                ui.label(design::display("Personas", 28.0_f32).color(p.text));
                ui.add_space(8.0_f32);
                design::state_card(
                    ui,
                    design::StateKind::Empty,
                    "No persona profiles available",
                    "Profiles become available when this workspace has persona identities.",
                    |_| {},
                );
                return;
            }
            let v = self.view.development.clone();
            if v.is_null() || v["persona"].as_str() != self.profile_persona.as_deref() {
                if let Some(persona) = self.profile_persona.clone() {
                    let display_name = self.persona_label(&persona);
                    let hue = persona_hue(&persona);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 10.0_f32;
                        let (sig_rect, _) = ui.allocate_exact_size(
                            egui::vec2(38.0_f32, 38.0_f32),
                            egui::Sense::hover(),
                        );
                        let spec = design::PersonaSigilSpec::seeded(&persona);
                        design::persona_sigil(ui, sig_rect, &display_name, hue, &spec);
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 1.0_f32;
                            ui.label(
                                design::display(display_name.as_str(), 26.0_f32).color(p.ink(hue)),
                            );
                            ui.label(
                                RichText::new(&persona)
                                    .monospace()
                                    .size(11.5_f32)
                                    .color(p.muted),
                            );
                        });
                    });
                    ui.add_space(10.0_f32);
                    if self.busy {
                        let fill = p.wash(theme::TEAL);
                        let resp = egui::Frame::new()
                            .fill(fill)
                            .stroke(Stroke::new(1.0_f32, p.border_for(theme::TEAL)))
                            .corner_radius(8)
                            .inner_margin(egui::Margin::symmetric(14, 12))
                            .show(ui, |ui| {
                                ui.set_min_width(ui.available_width());
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 10.0_f32;
                                    design::inline_calm_spinner(ui, 14.0_f32, p.accent);
                                    ui.label(
                                        RichText::new("Loading retained profile…")
                                            .strong()
                                            .color(p.text),
                                    );
                                });
                            })
                            .response;
                        design::specimen_card_chrome(
                            ui.painter(),
                            resp.rect,
                            8.0_f32,
                            Some(theme::TEAL),
                            p,
                            p.dark,
                        );
                    } else {
                        design::state_card(
                            ui,
                            design::StateKind::Empty,
                            "Profile unavailable",
                            "This profile is unavailable in the current inspection.",
                            |ui| {
                                if ui
                                    .button("Retry profile")
                                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                                    .clicked()
                                {
                                    self.send(Action::Development(persona));
                                }
                            },
                        );
                    }
                }
                return;
            }
            let persona_id = s(&v, "persona");
            let persona_name = s(&v, "label");
            let hue = persona_hue(persona_id);
            let masthead = studio_card(ui)
                .inner_margin(egui::Margin::symmetric(14, 11))
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(10.0_f32, 6.0_f32);
                        let (sig_rect, _) = ui.allocate_exact_size(
                            egui::vec2(42.0_f32, 42.0_f32),
                            egui::Sense::hover(),
                        );
                        let spec = design::PersonaSigilSpec::seeded(persona_id);
                        design::persona_sigil(ui, sig_rect, persona_name, hue, &spec);
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 3.0_f32;
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing = egui::vec2(7.0_f32, 4.0_f32);
                                ui.label(
                                    design::display(persona_name, 28.0_f32).color(p.ink(hue)),
                                );
                                design::pill_tag(ui, "AI Persona", theme::BLUE, false, false);
                                let raw_status = s(&v["lifecycle"], "status");
                                if !raw_status.is_empty() {
                                    let (status_label, status_tone) =
                                        format_lifecycle_status(raw_status, p);
                                    design::pill_tag(ui, &status_label, status_tone, false, true)
                                        .on_hover_text(format!("Lifecycle status: {raw_status}"));
                                }
                                if ui
                                    .add_enabled(!self.busy, egui::Button::new("Refresh profile"))
                                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                                    .clicked()
                                {
                                    self.send(Action::Development(persona_id.to_owned()));
                                }
                            });
                            ui.label(
                                RichText::new(persona_id)
                                    .monospace()
                                    .size(11.5_f32)
                                    .color(p.muted),
                            );
                        });
                    });
                })
                .response;
            design::specimen_card_chrome(
                ui.painter(),
                masthead.rect,
                8.0_f32,
                Some(hue),
                p,
                p.dark,
            );
            ui.add_space(10.0_f32);
            design::segmented_tabs(
                ui,
                ("persona-profile-tabs", persona_id),
                &mut self.profile_tab,
                &[
                    (0, "Character", None),
                    (1, "Characteristic fragments", None),
                    (3, "Fragment relationships", None),
                    (2, "Work & supporting records", None),
                ],
                Some(hue),
            );
            ui.add_space(8.0_f32);
            design::divider_h(ui);
            ui.add_space(8.0_f32);
            egui::ScrollArea::vertical()
                .id_salt(("persona-workspace", persona_id, self.profile_tab))
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    match self.profile_tab {
                        0 => self.persona_character(ui, &v),
                        1 => self.persona_fragments(ui, &v),
                        3 => self.persona_relationships(ui, &v),
                        _ => self.persona_work(ui, &v),
                    }
                    if v["truncated"] == true {
                        ui.add_space(8.0_f32);
                        ui.colored_label(
                            p.ink_on(theme::ACCENT, p.canvas),
                            "This inspection contains a subset of retained revisions.",
                        );
                    }
                    ui.add_space(14.0_f32);
                    design::divider_h(ui);
                    ui.add_space(6.0_f32);
                    ui.collapsing(
                        RichText::new("Technical record")
                            .size(theme::SMALL_TEXT)
                            .color(p.muted),
                        |ui| {
                            if !v["character"].is_null() {
                                ui.collapsing("Current character references & attribution", |ui| {
                                    json_view(ui, &v["character"]);
                                });
                            }
                            if !v["creation_origin"].is_null() {
                                ui.collapsing("Creation origin", |ui| {
                                    json_view(ui, &v["creation_origin"]);
                                });
                            }
                            ui.collapsing("Exact development record", |ui| json_view(ui, &v));
                        },
                    );
                });
        });
    }

    fn persona_character(&mut self, ui: &mut Ui, v: &Value) {
        let p = theme::palette(ui);
        if v["lifecycle"]["quarantined"] == true {
            let q_fill = p.wash(theme::CORAL);
            egui::Frame::new()
                .fill(q_fill)
                .stroke(Stroke::new(1.0_f32, p.border_for(theme::CORAL)))
                .corner_radius(8)
                .inner_margin(egui::Margin::symmetric(12, 9))
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.colored_label(
                        p.ink_on(theme::CORAL, q_fill),
                        "This identity is quarantined.",
                    );
                });
            ui.add_space(10.0_f32);
        }
        if v["character"].is_null() {
            design::state_card(
                ui,
                design::StateKind::Empty,
                "No accepted character account is available in this inspection.",
                "This does not establish whether a profile has never been authored or is unavailable here.",
                |_| {},
            );
        } else {
            studio_card(ui).show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.label(design::caption("Accepted character · authored descriptions", p.muted));
                ui.add_space(6.0_f32);
                ui.horizontal_wrapped(|ui| {
                    design::pill_tag(
                        ui,
                        &format!("Character revision {}", v["character"]["revision"]),
                        theme::BLUE,
                        true,
                        false,
                    );
                    if ui
                        .button("Read characteristic fragments")
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .clicked()
                    {
                        self.profile_tab = 1;
                    }
                });
                ui.add_space(4.0_f32);
                ui.weak("These descriptions express character and modeled state. They are not measured personality scores or evidence of capability.");
                let development = &v["character_development"];
                if development["status"] == "recorded" {
                    ui.add_space(8.0_f32);
                    design::divider_h(ui);
                    ui.add_space(8.0_f32);
                    let counted_value = |value: &Value, singular: &str, plural: &str| {
                        value
                            .as_u64()
                            .map(|n| counted(n, singular, plural))
                            .unwrap_or_else(|| format!("{value} {plural}"))
                    };
                    ui.label(format!(
                        "Since tracking began: {} · {} changed fragments · {}",
                        counted_value(&development["ordinary_decisions"], "decision", "decisions"),
                        counted_value(
                            &development["accepted_fragment_revision_decisions"],
                            "decision",
                            "decisions"
                        ),
                        counted_value(
                            &development["accepted_character_changes"],
                            "character update",
                            "character updates"
                        )
                    ));
                    ui.label(format!(
                        "{} chose no fragment change.",
                        counted_value(
                            &development["consecutive_no_change_choices"],
                            "consecutive decision",
                            "consecutive decisions"
                        )
                    ));
                    let choice = &development["last_choice"];
                    ui.collapsing("Latest maintenance choice", |ui| {
                        ui.label(format!("{} · {}", s(choice, "invocation"), s(choice, "work")));
                        theme::message_body(ui, s(&choice["authored_maintenance"], "reason"));
                    });
                    ui.add_space(2.0_f32);
                    ui.weak("Initial authorship is excluded. Revisions alone do not prove improvement, and unchanged character can be appropriate.");
                }
            });
            for (key, title_text, vocabulary) in [
                ("ocean", "Stable tendencies", "OCEAN"),
                ("vad", "Baseline affect", "MODELED VAD"),
            ] {
                ui.add_space(10.0_f32);
                studio_card(ui).show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    design::section_header(ui, title_text, Some(vocabulary));
                    if let Some(traits) = v["character"][key].as_object() {
                        ui.spacing_mut().item_spacing.y = 8.0_f32;
                        for (name, value) in traits {
                            egui::Frame::new()
                                .fill(p.field)
                                .stroke(Stroke::new(1.0_f32, p.border))
                                .corner_radius(8)
                                .inner_margin(egui::Margin::symmetric(11, 9))
                                .show(ui, |ui| {
                                    ui.set_min_width(ui.available_width());
                                    ui.label(design::caption(&name.replace('_', " "), p.muted));
                                    ui.add_space(3.0_f32);
                                    if let Some(text) = value.as_str() {
                                        theme::message_body(ui, text);
                                    } else {
                                        super::super::data_view::parameters(ui, value);
                                    }
                                });
                        }
                    }
                });
            }
        }
        if !v["transient_affect"]["context"].is_null()
            && v["transient_affect"]["context"]["status"] != "none_retained"
        {
            ui.add_space(10.0_f32);
            studio_card(ui).show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.label(design::caption("Transient affect", p.muted));
                ui.add_space(4.0_f32);
                ui.collapsing(
                    "Transient modeled affect · separate from baseline character",
                    |ui| {
                        super::super::data_view::parameters(ui, &v["transient_affect"]);
                    },
                );
            });
        }
        let selection = &self.view.inspection["settings"]["persona_models"][s(v, "persona")];
        ui.add_space(10.0_f32);
        studio_card(ui).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            design::section_header(ui, "Inference configuration", Some("SAVED SETTINGS"));
            let setting_or_default = |key: &str| {
                let raw = s(selection, key).trim();
                if raw.is_empty() {
                    "Workspace default"
                } else {
                    raw
                }
            };
            theme::property(ui, "Model", setting_or_default("model"));
            theme::property(ui, "Provider", setting_or_default("provider"));
            theme::property(ui, "Reasoning", setting_or_default("effort"));
        });
    }

    fn persona_fragments(&mut self, ui: &mut Ui, v: &Value) {
        let p = theme::palette(ui);
        ui.weak("Characteristic fragments express voice, behavior, dispositions, and standards. Knowledge, tools, skills, data, and factual history are supporting assets.");
        ui.add_space(6.0_f32);
        design::search_field(
            ui,
            &mut self.profile_filter,
            "Find a fragment, author, or phrase…",
            "persona-fragments-filter",
        );
        ui.add_space(5.0_f32);
        let query = self.profile_filter.trim().to_lowercase();
        let revisions = models_at(v, "characteristic_revisions");
        let in_scope_count = revisions
            .iter()
            .filter(|r| self.profile_history || r["current"] == true)
            .count();
        let matching: Vec<&Value> = revisions
            .iter()
            .filter(|r| {
                (self.profile_history || r["current"] == true)
                    && (query.is_empty()
                        || s(r, "source").to_lowercase().contains(&query)
                        || s(r, "recorded_author").to_lowercase().contains(&query)
                        || models_at(&r["context"], "entries").iter().any(|entry| {
                            s(entry, "text").to_lowercase().contains(&query)
                                || s(entry, "path").to_lowercase().contains(&query)
                        }))
            })
            .collect();
        let shown = matching.len();

        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(8.0_f32, 4.0_f32);
            ui.checkbox(&mut self.profile_history, "Include historical revisions");
            let count_text = if query.is_empty() {
                counted(shown as u64, "revision", "revisions")
            } else {
                format!("{shown} of {in_scope_count} matching")
            };
            design::pill_tag(ui, &count_text, p.muted, true, false);
            if !query.is_empty()
                && ui
                    .small_button("Clear filter")
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .clicked()
            {
                self.profile_filter.clear();
            }
        });
        ui.add_space(6.0_f32);

        let mut primary_opened = false;
        for revision in matching {
            let is_current = revision["current"] == true;
            let open_by_default = is_current && !primary_opened;
            if open_by_default {
                primary_opened = true;
            }
            let path = models_at(&revision["context"], "entries")
                .first()
                .map(|entry| s(entry, "path"))
                .filter(|path| !path.is_empty())
                .unwrap_or_else(|| s(revision, "source"));
            studio_card(ui)
                .inner_margin(egui::Margin::symmetric(12, 9))
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    egui::CollapsingHeader::new(format!(
                        "{} · revision {} · {}",
                        path,
                        revision["revision"],
                        if is_current { "file head" } else { "historical" },
                    ))
                    .id_salt((s(revision, "source"), revision["revision"].to_string()))
                    .default_open(open_by_default)
                    .show(ui, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(format!(
                                "Recorded author: {}",
                                self.persona_label(s(revision, "recorded_author"))
                            ));
                            if is_current {
                                design::pill_tag(ui, "File head", theme::TEAL, false, false);
                            } else {
                                design::pill_tag(ui, "Historical", p.muted, false, false);
                            }
                            if revision["source_retired"] == true {
                                design::pill_tag(ui, "Retired source", theme::ACCENT, false, false);
                            }
                        });
                        // A source head and a current-character designation are distinct.
                        // Show the exact references, including any range, without claiming
                        // that the entire revision is designated or was supplied later.
                        let references: Vec<_> = models_at(&v["character"], "own_voice")
                            .iter()
                            .filter(|reference| {
                                reference["source"] == revision["source"]
                                    && reference["revision"] == revision["revision"]
                            })
                            .cloned()
                            .collect();
                        for entry in models_at(&revision["context"], "entries") {
                            match fragment_map::entry_scope(entry, revision) {
                                "fragments" => {
                                    ui.add_space(4.0_f32);
                                    ui.strong(s(entry, "path"));
                                    theme::message_body(ui, s(entry, "text"));
                                }
                                scope => {
                                    let label = if scope == "assets" {
                                        "Supporting asset qualification"
                                    } else {
                                        "Qualification · scope unavailable"
                                    };
                                    ui.collapsing(format!("{label}: {}", s(entry, "path")), |ui| {
                                        theme::message_body(ui, s(entry, "text"));
                                        json_view(ui, &entry["reference"]);
                                    });
                                }
                            }
                        }
                        ui.add_space(6.0_f32);
                        design::divider_h(ui);
                        ui.add_space(3.0_f32);
                        ui.collapsing(
                            RichText::new("Technical record")
                                .size(theme::SMALL_TEXT)
                                .color(p.muted),
                            |ui| {
                                if !references.is_empty() {
                                    ui.collapsing(
                                        "Current character references into this revision",
                                        |ui| {
                                            json_view(ui, &json!(references));
                                        },
                                    );
                                }
                                ui.collapsing("Authorship and full qualifications", |ui| {
                                    json_view(ui, revision)
                                });
                            },
                        );
                    });
                });
            ui.add_space(8.0_f32);
        }
        if shown == 0 {
            let (empty_title, empty_detail) = if revisions.is_empty() {
                (
                    "No characteristic revisions",
                    "No characteristic revisions are available in this inspection.",
                )
            } else {
                (
                    "No matching fragments",
                    "No fragments match this search and revision filter.",
                )
            };
            design::state_card(ui, design::StateKind::Empty, empty_title, empty_detail, |ui| {
                if !revisions.is_empty() && !self.profile_filter.trim().is_empty()
                    && ui
                        .button("Clear filter")
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .clicked()
                {
                    self.profile_filter.clear();
                } else if !revisions.is_empty()
                    && !self.profile_history
                    && ui
                        .button("Include historical revisions")
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .clicked()
                {
                    self.profile_history = true;
                }
            });
        }
    }

    fn persona_work(&mut self, ui: &mut Ui, v: &Value) {
        let p = theme::palette(ui);
        let persona = s(v, "persona");
        let tasks: Vec<_> = models_at(&self.view.inspection, "works")
            .iter()
            .filter(|work| {
                models_at(work, "participants")
                    .iter()
                    .any(|part| part["persona"] == persona)
            })
            .cloned()
            .collect();
        let count_meta = counted(tasks.len() as u64, "task", "tasks");
        design::section_header(ui, "Participation across tasks", Some(&count_meta));
        ui.weak("Follow task conversations, recorded files, and activity as supporting records. Participation alone does not establish an accepted responsibility or a successful outcome.");
        ui.add_space(8.0_f32);
        if tasks.is_empty() {
            design::state_card(
                ui,
                design::StateKind::Empty,
                "No listed task participation",
                "This persona has no participation in the listed tasks. Their identity and available character remain inspectable.",
                |_| {},
            );
        }
        for task in tasks {
            let id = s(&task, "id");
            let phase = s(&task, "phase");
            ui.push_id(id, |ui| {
                studio_card(ui).show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.add(egui::Label::new(RichText::new(s(&task, "need")).strong()).wrap());
                    ui.add_space(4.0_f32);
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new(id).monospace().size(11.5_f32).color(p.muted));
                        if !phase.is_empty() {
                            let (phase_label, phase_tone) = format_lifecycle_status(phase, p);
                            design::pill_tag(ui, &phase_label, phase_tone, false, false);
                        }
                    });
                    ui.add_space(6.0_f32);
                    ui.horizontal_wrapped(|ui| {
                        for (tab, label) in [
                            (0, "Conversation"),
                            (1, "Files & citations"),
                            (3, "Activity"),
                        ] {
                            if ui
                                .add_enabled(!self.busy, egui::Button::new(label))
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .clicked()
                            {
                                self.open_task(id.to_owned(), tab, Some(persona.to_owned()));
                            }
                        }
                        if ui
                            .add_enabled(!self.busy, egui::Button::new("Responsibilities"))
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .clicked()
                        {
                            self.open_task(id.to_owned(), 0, Some(persona.to_owned()));
                            self.conversation_mode = 1;
                        }
                    });
                });
            });
            ui.add_space(8.0_f32);
        }
    }
}

fn studio_card(ui: &Ui) -> egui::Frame {
    let p = theme::palette(ui);
    egui::Frame::new()
        .fill(p.panel)
        .stroke(Stroke::new(1.0_f32, p.border))
        .corner_radius(8)
        .inner_margin(egui::Margin::symmetric(14, 12))
        .shadow(p.shadow())
}

fn roster_persona_row(
    ui: &mut Ui,
    id: &str,
    label: &str,
    scope: &str,
    hue: Color32,
    selected: bool,
) -> bool {
    let p = theme::palette(ui);
    let fill = if selected { p.wash(hue) } else { p.field };
    let border = if selected { p.border_for(hue) } else { p.border };
    let title_col = if selected {
        p.ink_on(hue, fill)
    } else {
        p.text
    };
    let scope_col = p.ink_on(p.muted, fill);
    let resp = egui::Frame::new()
        .fill(fill)
        .stroke(Stroke::new(1.0_f32, border))
        .corner_radius(8)
        .inner_margin(egui::Margin::symmetric(9, 7))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0_f32;
                let (sig_rect, _) =
                    ui.allocate_exact_size(egui::vec2(28.0_f32, 28.0_f32), egui::Sense::hover());
                let spec = design::PersonaSigilSpec::seeded(id);
                design::persona_sigil(ui, sig_rect, label, hue, &spec);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 1.0_f32;
                    ui.add(
                        egui::Label::new(
                            RichText::new(label)
                                .size(13.5_f32)
                                .strong()
                                .color(title_col),
                        )
                        .truncate()
                        .selectable(false),
                    );
                    ui.add(
                        egui::Label::new(
                            RichText::new(scope).size(11.5_f32).color(scope_col),
                        )
                        .truncate()
                        .selectable(false),
                    );
                });
            });
        })
        .response;
    let hit = ui
        .interact(
            resp.rect,
            ui.id().with(("persona-roster-row", id)),
            egui::Sense::click(),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(id);
    if hit.hovered() && !selected {
        ui.painter().rect_stroke(
            resp.rect,
            8.0_f32,
            Stroke::new(1.0_f32, p.border_for(hue)),
            egui::StrokeKind::Inside,
        );
    }
    if selected {
        let r = resp.rect;
        ui.painter().rect_filled(
            egui::Rect::from_min_max(
                egui::pos2(r.left() + 1.5_f32, r.top() + 5.0_f32),
                egui::pos2(r.left() + 4.0_f32, r.bottom() - 5.0_f32),
            ),
            1.5_f32,
            p.ink(hue),
        );
    }
    hit.clicked()
}

fn format_lifecycle_status(raw: &str, p: theme::Palette) -> (String, Color32) {
    let clean = raw.trim();
    let label = match clean {
        "active" => "Active".to_owned(),
        "quarantined" => "Quarantined".to_owned(),
        "retired" => "Retired".to_owned(),
        "archived" => "Archived".to_owned(),
        "paused" => "Paused".to_owned(),
        "open" => "Open".to_owned(),
        "completed" => "Completed".to_owned(),
        "closed" => "Closed".to_owned(),
        other => {
            let mut chars: Vec<char> = other.replace('_', " ").chars().collect();
            if let Some(first) = chars.first_mut() {
                first.make_ascii_uppercase();
            }
            chars.into_iter().collect()
        }
    };
    let tone = match clean {
        "active" | "open" | "completed" => theme::GREEN,
        "quarantined" => theme::CORAL,
        "paused" => p.amber,
        "retired" | "archived" | "closed" => p.muted,
        _ => theme::TEAL,
    };
    (label, tone)
}

fn linear_to_srgb_u8(linear: f32) -> u8 {
    let c = linear.clamp(0.0_f32, 1.0_f32);
    let encoded = if c <= 0.003_130_8_f32 {
        12.92_f32 * c
    } else {
        1.055_f32 * c.powf(1.0_f32 / 2.4_f32) - 0.055_f32
    };
    (encoded * 255.0_f32).round().clamp(0.0_f32, 255.0_f32) as u8
}

fn persona_hue(id: &str) -> Color32 {
    let mut hash = id.bytes().fold(0x811c_9dc5_u32, |h, byte| {
        (h ^ u32::from(byte)).wrapping_mul(0x0100_0193)
    });
    hash ^= hash >> 16;
    hash = hash.wrapping_mul(0x85eb_ca6b);
    hash ^= hash >> 13;
    hash = hash.wrapping_mul(0xc2b2_ae35);
    hash ^= hash >> 16;
    let t = ((hash >> 8) as f32) / 16_777_216.0_f32;
    let hue_deg = (146.0_f32 + t * 302.0_f32) % 360.0_f32;
    let h = hue_deg.to_radians();
    let l = 0.76_f32;
    let c = 0.115_f32;
    let a = c * h.cos();
    let b = c * h.sin();
    let l_ = l + 0.396_337_78_f32 * a + 0.215_803_76_f32 * b;
    let m_ = l - 0.105_561_35_f32 * a - 0.063_854_17_f32 * b;
    let s_ = l - 0.089_484_18_f32 * a - 1.291_485_5_f32 * b;
    let l3 = l_ * l_ * l_;
    let m3 = m_ * m_ * m_;
    let s3 = s_ * s_ * s_;
    let r_lin = 4.076_741_7_f32 * l3 - 3.307_711_6_f32 * m3 + 0.230_969_94_f32 * s3;
    let g_lin = -1.268_438_0_f32 * l3 + 2.609_757_4_f32 * m3 - 0.341_319_40_f32 * s3;
    let b_lin = -0.004_196_086_f32 * l3 - 0.703_418_60_f32 * m3 + 1.707_614_7_f32 * s3;
    Color32::from_rgb(
        linear_to_srgb_u8(r_lin),
        linear_to_srgb_u8(g_lin),
        linear_to_srgb_u8(b_lin),
    )
}
