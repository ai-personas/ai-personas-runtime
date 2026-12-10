//! A role declaration is a transaction. Reviewing a later edition only changes
//! the basis of this window's draft, and only if the operator asks for that.
use super::*;
use ai_personas::neural::task_roles::Role;

#[derive(Clone, PartialEq, Eq)]
pub(in crate::desktop::neural) struct Draft {
    pub(super) work: String,
    pub(super) operator: String,
    brief: String,
    base: Option<String>,
    role: Role,
    note: String,
}

pub(super) struct Terms<'a> {
    pub brief: &'a str,
    pub body: &'a Value,
    pub mine: Option<&'a Value>,
    pub other_owner: bool,
}

impl Terms<'_> {
    pub fn joined(&self) -> bool {
        self.mine.is_some_and(|r| r["state"] == "active")
    }
    fn base(&self) -> Option<&str> {
        self.mine.and_then(|r| r["reference"].as_str())
    }
}

fn edition_link(ui: &mut Ui, label: &str, reference: &str, action: &mut Option<Action>) {
    if ui
        .link(format!("{label} {} ↗", brief_terms::revision(reference)))
        .on_hover_text(reference)
        .clicked()
    {
        *action = Some(Action::Inspect(reference.into()));
    }
}

fn same_or_newer(old: &str, new: &str) -> bool {
    let (Some((a, i)), Some((b, j))) = (old.rsplit_once('@'), new.rsplit_once('@')) else {
        return false;
    };
    a == b
        && i.parse::<u64>()
            .ok()
            .zip(j.parse::<u64>().ok())
            .is_some_and(|(i, j)| i > 0 && j >= i)
}

impl Draft {
    pub(super) fn open(work: &str, operator: &str, now: &Terms) -> Self {
        let active = now.mine.filter(|_| now.joined());
        Self {
            work: work.into(),
            operator: operator.into(),
            brief: now.brief.into(),
            base: now.base().map(str::to_owned),
            role: if active.is_some_and(|r| r["role"] == "owner") {
                Role::Owner
            } else {
                Role::Contributor
            },
            note: active.map_or("", |r| s(r, "note")).into(),
        }
    }

    pub(super) fn command(&self) -> Command {
        Command::TaskRole {
            work: self.work.clone(),
            brief: self.brief.clone(),
            base: self.base.clone(),
            role: self.role,
            note: self.note.trim().into(),
        }
    }

    fn review(&mut self, ui: &mut Ui, now: &Terms, writable: bool, action: &mut Option<Action>) {
        let p = theme::palette(ui);
        let fill = p.wash(theme::ACCENT);
        let warn = p.ink_on(theme::ACCENT, fill);
        let body_ink = p.ink_on(p.text, fill);
        let muted_ink = p.ink_on(p.muted, fill);
        egui::Frame::new()
            .fill(fill)
            .stroke(Stroke::new(0.85_f32, p.border_for(theme::ACCENT)))
            .corner_radius(6)
            .inner_margin(egui::Margin::symmetric(10, 8))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                if self.brief != now.brief {
                    ui.add(
                        egui::Label::new(
                            design::semibold(
                                format!(
                                    "Brief {} is current. Your draft still uses brief {}.",
                                    brief_terms::revision(now.brief),
                                    brief_terms::revision(&self.brief)
                                ),
                                13.0_f32,
                            )
                            .color(warn),
                        )
                        .wrap(),
                    );
                    if let Some(last) = now.body["amendments"].as_array().and_then(|a| a.last()) {
                        let amend_text = s(last, "text");
                        ui.add_space(3.0_f32);
                        ui.label(
                            design::medium(
                                format!("Latest amendment · {}", s(last, "author")),
                                12.0_f32,
                            )
                            .color(muted_ink),
                        );
                        if !amend_text.trim().is_empty() {
                            if amend_text.chars().count() > 220 {
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(document::excerpt(amend_text, 220))
                                            .size(13.0_f32)
                                            .color(body_ink),
                                    )
                                    .wrap(),
                                );
                            } else {
                                document::message_markdown(ui, amend_text);
                            }
                        }
                    }
                    let mut link = None;
                    brief_terms::show(ui, now.brief, now.body, "Read current terms", &mut link);
                    if let Some(link) = link {
                        *action = Some(Action::BriefSource(link));
                    }
                }
                if self.base.as_deref() != now.base() {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            RichText::new("Your recorded part changed.")
                                .size(13.0_f32)
                                .color(body_ink),
                        );
                        if let Some(base) = now.base() {
                            edition_link(ui, "Current role", base, action);
                        } else {
                            ui.label(
                                RichText::new("No current declaration found.")
                                    .size(theme::SMALL_TEXT)
                                    .color(muted_ink),
                            );
                        }
                    });
                }
                let forward = same_or_newer(&self.brief, now.brief)
                    && self
                        .base
                        .as_deref()
                        .is_none_or(|old| now.base().is_some_and(|new| same_or_newer(old, new)));
                if now.body["phase"] != "open" {
                    return;
                }
                if !forward {
                    ui.add(
                        egui::Label::new(
                            RichText::new(
                                "The board does not show a successor to this draft’s basis. Refresh before choosing new terms.",
                            )
                            .size(theme::SMALL_TEXT)
                            .color(muted_ink),
                        )
                        .wrap(),
                    );
                } else if ui
                    .add_enabled_ui(writable, |ui| {
                        theme::tinted_btn(ui, "Use current terms for this draft", theme::ACCENT)
                    })
                    .inner
                    .on_hover_text("Keep the role and note. Nothing is filed until you save.")
                    .clicked()
                {
                    self.brief = now.brief.into();
                    self.base = now.base().map(str::to_owned);
                }
            });
    }

    /// Return true only when the operator explicitly discards the draft.
    pub(super) fn show(
        &mut self,
        ui: &mut Ui,
        now: &Terms,
        busy: bool,
        saving: bool,
        action: &mut Option<Action>,
    ) -> bool {
        let p = theme::palette(ui);
        let role_color = match self.role {
            Role::Owner => TEAL,
            Role::Contributor => theme::BLUE,
            Role::Leave => theme::ACCENT,
        };
        ui.add_space(6.0_f32);
        design::divider_h(ui);
        ui.add_space(6.0_f32);
        ui.vertical(|ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                let (crest_r, _) =
                    ui.allocate_exact_size(egui::Vec2::splat(20.0_f32), egui::Sense::hover());
                paint_human_crest(ui, crest_r, role_color, true);
                ui.label(
                    design::semibold(format!("My part · {}", self.operator), 14.5_f32)
                        .color(p.text),
                );
                meta_chip(ui, "Operator draft", role_color, None);
            });
            ui.add_space(3.0_f32);
            ui.horizontal_wrapped(|ui| {
                ui.label(design::caption("Draft basis", p.muted_subtle()));
                edition_link(ui, "Brief", &self.brief, action);
                if let Some(base) = &self.base {
                    edition_link(ui, "Role edition", base, action);
                } else {
                    ui.label(
                        RichText::new("No prior role")
                            .size(12.0_f32)
                            .color(p.muted_subtle()),
                    );
                }
            });
            let current = self.brief == now.brief && self.base.as_deref() == now.base();
            let open = now.body["phase"] == "open";
            if !current {
                ui.add_space(4.0_f32);
                self.review(ui, now, !busy, action);
            }
            if !open {
                ui.add(
                    egui::Label::new(
                        RichText::new(
                            "The activity is not open. You can copy or discard this note, but not file it.",
                        )
                        .size(theme::SMALL_TEXT)
                        .color(p.muted_subtle()),
                    )
                    .wrap(),
                );
            } else if self.role == Role::Owner && now.other_owner {
                ui.add(
                    egui::Label::new(
                        RichText::new(
                            "Another person owns the task. You can contribute without taking it over.",
                        )
                        .size(theme::SMALL_TEXT)
                        .color(p.ink(theme::ACCENT)),
                    )
                    .wrap(),
                );
            } else if self.role == Role::Leave && !now.joined() {
                ui.add(
                    egui::Label::new(
                        RichText::new("You no longer have an active role to leave.")
                            .size(theme::SMALL_TEXT)
                            .color(p.ink(theme::ACCENT)),
                    )
                    .wrap(),
                );
            }
            ui.add_space(6.0_f32);
            let rail_fill = if p.dark { p.plinth } else { p.header };
            egui::Frame::new()
                .fill(rail_fill)
                .stroke(Stroke::new(1.0_f32, p.hairline))
                .corner_radius(7)
                .inner_margin(egui::Margin::same(3))
                .show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(4.0_f32, 4.0_f32);
                        role_segment_pill(
                            ui,
                            &mut self.role,
                            Role::Contributor,
                            "Contribute",
                            theme::BLUE,
                            open && !busy,
                        );
                        role_segment_pill(
                            ui,
                            &mut self.role,
                            Role::Owner,
                            "Own task",
                            TEAL,
                            open && !busy && !now.other_owner,
                        );
                        if now.joined() || self.role == Role::Leave {
                            role_segment_pill(
                                ui,
                                &mut self.role,
                                Role::Leave,
                                "Leave role",
                                theme::ACCENT,
                                open && !busy,
                            );
                        }
                    });
                });
            ui.add_space(6.0_f32);
            ui.add(
                egui::Label::new(
                    design::medium(
                        match self.role {
                            Role::Owner => "What follow-through are you taking on for the task?",
                            Role::Contributor => {
                                "What are you contributing? You don’t have to own the task."
                            }
                            Role::Leave => "What are you leaving unfinished or handing back?",
                        },
                        13.5_f32,
                    )
                    .color(p.text),
                )
                .wrap(),
            );
            let note_hint = match self.role {
                Role::Owner => "Describe the task follow-through you are taking on…",
                Role::Contributor => "Describe what you are contributing to this activity…",
                Role::Leave => "Explain what you are handing back or leaving unfinished…",
            };
            ui.add(
                egui::TextEdit::multiline(&mut self.note)
                    .id_salt(("role-note", &self.work, &self.operator))
                    .hint_text(note_hint)
                    .desired_width(f32::INFINITY)
                    .desired_rows(2),
            );
            ui.add(
                egui::Label::new(
                    RichText::new(if saving {
                        "Saving the submitted wording… Any further edits stay in this window."
                    } else {
                        "Only in this window until saved. Saving declares your part; it does not take an outside step or accept a delivery."
                    })
                    .size(11.5_f32)
                    .color(p.muted_subtle()),
                )
                .wrap(),
            );
            ui.add_space(6.0_f32);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(8.0_f32, 4.0_f32);
                let valid = open
                    && current
                    && !busy
                    && !self.note.trim().is_empty()
                    && (self.role != Role::Owner || !now.other_owner)
                    && (self.role != Role::Leave || now.joined());
                let submit_label = if self.role == Role::Leave {
                    "Leave this role"
                } else {
                    "Save my part"
                };
                if ui
                    .add_enabled_ui(valid, |ui| theme::primary_btn(ui, submit_label))
                    .inner
                    .clicked()
                {
                    *action = Some(Action::SetRole(self.clone()));
                }
                let mut discard = ui.add_enabled(
                    !busy,
                    egui::Button::new("Discard draft").wrap_mode(egui::TextWrapMode::Extend),
                );
                if !busy {
                    discard = discard.on_hover_cursor(egui::CursorIcon::PointingHand);
                }
                discard.clicked()
            })
            .inner
        })
        .inner
    }
}

fn role_segment_pill(
    ui: &mut Ui,
    current: &mut Role,
    value: Role,
    label: &str,
    tone: Color32,
    enabled: bool,
) {
    let p = theme::palette(ui);
    let enabled = enabled && ui.is_enabled();
    let active = *current == value;
    let fill = if active {
        p.wash(tone)
    } else {
        Color32::TRANSPARENT
    };
    let ink = if active {
        p.ink_on(tone, fill)
    } else if enabled {
        p.muted
    } else {
        p.muted_subtle()
    };
    let label_rich = if active {
        design::semibold(label, 13.0_f32)
    } else {
        design::medium(label, 13.0_f32)
    };
    let galley = egui::WidgetText::from(label_rich).into_galley(
        ui,
        Some(egui::TextWrapMode::Extend),
        f32::INFINITY,
        egui::FontSelection::Default,
    );
    let dot_space = 12.0_f32;
    let pad_x = 10.0_f32;
    let pad_y = 4.5_f32;
    let size = egui::vec2(
        (pad_x * 2.0_f32 + dot_space + galley.size().x).ceil(),
        (galley.size().y + pad_y * 2.0_f32).max(26.0_f32).ceil(),
    );
    let sense = if enabled {
        egui::Sense::click()
    } else {
        egui::Sense::hover()
    };
    let (rect, mut resp) = ui.allocate_exact_size(size, sense);
    if enabled {
        resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    }
    let hovered = enabled && (resp.hovered() || resp.has_focus());
    let final_fill = if active {
        fill
    } else if hovered {
        p.hover.gamma_multiply(0.82_f32)
    } else {
        Color32::TRANSPARENT
    };
    let text_col = if active {
        ink
    } else if hovered {
        p.text
    } else {
        ink
    };
    let stroke = if resp.has_focus() {
        Stroke::new(1.25_f32, p.ink(tone))
    } else if active {
        Stroke::new(1.0_f32, p.border_for(tone))
    } else {
        Stroke::NONE
    };
    let painter = ui.painter();
    if final_fill != Color32::TRANSPARENT {
        painter.rect_filled(rect, 5.0_f32, final_fill);
    }
    if stroke != Stroke::NONE {
        painter.rect_stroke(rect, 5.0_f32, stroke, egui::StrokeKind::Inside);
    }
    let dot_c = egui::pos2(rect.left() + pad_x + 3.0_f32, rect.center().y);
    let dot_col = if active {
        ink
    } else if enabled {
        p.ink(tone).gamma_multiply(0.75_f32)
    } else {
        p.muted.gamma_multiply(0.45_f32)
    };
    painter.circle_filled(dot_c, 2.5_f32, dot_col);
    let gh = galley.size().y;
    painter.galley(
        egui::pos2(rect.left() + pad_x + dot_space, rect.center().y - gh * 0.5_f32),
        galley,
        text_col,
    );
    resp.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, enabled, active, label)
    });
    if enabled && resp.clicked() {
        *current = value;
    }
}
