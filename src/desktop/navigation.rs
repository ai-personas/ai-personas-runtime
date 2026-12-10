//! Shared navigation keeps task scope, people, and conversation filters coherent.
use super::*;
use std::collections::BTreeMap;

impl App {
    pub(super) fn persona_catalog(&self) -> BTreeMap<String, String> {
        let mut people = BTreeMap::new();
        if let Some(labels) = self.view.inspection["settings"]["persona_labels"].as_object() {
            for (id, label) in labels {
                people.insert(id.clone(), label.as_str().unwrap_or(id).to_owned());
            }
        }
        for work in models_at(&self.view.inspection, "works") {
            for person in models_at(work, "participants") {
                let id = s(person, "persona");
                if !id.is_empty() {
                    people
                        .entry(id.to_owned())
                        .or_insert_with(|| person["label"].as_str().unwrap_or(id).to_owned());
                }
            }
        }
        people
    }

    pub(super) fn clear_conversation_filters(&mut self) {
        self.conversation_filter.clear();
        self.conversation_persona = None;
        self.conversation_route = None;
        self.conversation_both_directions = false;
        self.conversation_channel = 0;
        self.conversation_page = 0;
        self.conversation_target = None;
        self.highlight_message = None;
        self.scroll_to_message = false;
    }

    pub(super) fn open_task(&mut self, work: String, tab: usize, persona: Option<String>) {
        if self.busy {
            return;
        }
        self.tab = tab;
        self.inspected_persona = persona;
        self.clear_conversation_filters();
        self.conversation_mode = 0;
        self.conversation_inputs = false;
        if self.view.selected.as_ref() != Some(&work) {
            self.send(Action::Select(work));
        }
    }

    pub(super) fn open_profile(&mut self, persona: String) {
        if self.busy {
            return;
        }
        self.tab = 6;
        self.inspected_persona = Some(persona.clone());
        if self.profile_persona.as_ref() != Some(&persona) {
            self.profile_filter.clear();
            self.profile_history = false;
            self.profile_tab = 0;
        }
        if self.profile_persona.as_ref() != Some(&persona)
            || self.view.development["persona"].as_str() != Some(&persona)
        {
            self.send(Action::Development(persona));
        }
    }

    pub(super) fn open_exchange(&mut self, from: String, to: String, message: Option<String>) {
        self.clear_conversation_filters();
        self.tab = 0;
        self.conversation_mode = 0;
        self.conversation_inputs = false;
        self.conversation_route = Some((from, to));
        self.conversation_target = message;
    }

    pub(super) fn persona_link(&mut self, ui: &mut Ui, id: &str) {
        let label = self.persona_label(id);
        let known = self.persona_catalog().contains_key(id)
            || self.view.conversation["persona_labels"].get(id).is_some();
        let p = theme::palette(ui);
        if known {
            let ink = p.ink(p.accent);
            if ui
                .add_enabled(
                    !self.busy,
                    egui::Button::new(design::semibold(label, 14.0_f32).color(ink)).frame(false),
                )
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text(format!("{id} · open persona profile"))
                .clicked()
            {
                self.open_profile(id.to_owned());
            }
        } else {
            ui.label(design::semibold(label, 14.0_f32).color(p.text));
        }
    }

    pub(super) fn workspace_navigation(&mut self, ui: &mut Ui) {
        let p = theme::palette(ui);
        let active_bar = p.ink_on(p.accent, p.header);
        let nav_tab = |ui: &mut Ui, active: bool, label: &str| -> bool {
            let text = if active {
                design::semibold(label, 13.5_f32).color(p.text)
            } else {
                design::medium(label, 13.5_f32).color(p.muted)
            };
            let resp = ui
                .selectable_label(active, text)
                .on_hover_cursor(egui::CursorIcon::PointingHand);
            if active {
                let r = resp.rect;
                let bar = egui::Rect::from_min_max(
                    egui::pos2(r.left() + 4.0_f32, r.bottom() - 2.0_f32),
                    egui::pos2(r.right() - 4.0_f32, r.bottom()),
                );
                ui.painter().rect_filled(bar, 1.0_f32, active_bar);
            }
            resp.clicked()
        };
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0_f32;
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
            for (tab, label) in [(5, "Overview"), (6, "Personas")] {
                if nav_tab(ui, self.tab == tab, label) {
                    self.tab = tab;
                }
            }
            design::divider_v(ui, 16.0_f32);
            let task_available = self.selected().is_some();
            ui.add_enabled_ui(task_available, |ui| {
                for (mode, label) in [(0, "Conversation"), (1, "Collaboration")] {
                    if nav_tab(ui, self.tab == 0 && self.conversation_mode == mode, label) {
                        self.tab = 0;
                        self.conversation_mode = mode;
                    }
                }
                for (tab, label) in [
                    (1, "Files"),
                    (2, "Questions"),
                    (3, "Activity"),
                    (4, "Sessions"),
                ] {
                    if nav_tab(ui, self.tab == tab, label) {
                        self.tab = tab;
                    }
                }
            });
        });
    }
}
