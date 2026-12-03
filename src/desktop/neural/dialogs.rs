use super::*;
use ai_personas::neural::input_files::{CapturedFile, InputFiles};
mod amendment;
mod connection;
mod invitation;
mod resume;
mod resume_all;
pub(super) use resume::RecipientState;

#[derive(Default)]
pub(super) struct SourceFiles {
    picker: super::input_files::Picker,
    files: Vec<CapturedFile>,
}

pub(super) struct SourceEdition {
    reference: String,
    title: String,
    issuer: String,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Action {
    Message,
    Invite,
}

impl Action {
    fn title(self) -> &'static str {
        match self {
            Self::Message => "Write a message",
            Self::Invite => "Invite a persona",
        }
    }
}

struct ModalChrome {
    window_id: &'static str,
    category: &'static str,
    icon: Option<Icon>,
    accent: Color32,
    default_w: f32,
    default_h: f32,
}

pub(super) enum Dialog {
    Resume(resume::Form),
    ResumeAll(resume_all::Form),
    Amendment(amendment::Form),
    Agreement(agreements::Form),
    ActivityState {
        work: String,
        expected: String,
        reopen: bool,
        reason: String,
    },
    Activity {
        social: bool,
        text: String,
        edition: Option<SourceEdition>,
        roster: invitation::Roster,
        sources: SourceFiles,
        retry: Option<(String, String)>,
    },
    Participation {
        work: String,
        title: String,
        action: Action,
        person: String,
        text: String,
        reply_to: Option<(String, String)>,
        sources: SourceFiles,
    },
    Persona {
        name: String,
        seed: String,
        provider: String,
    },
    Review(edition_review::Form),
    Reasoning {
        persona: String,
        expected: String,
        model: String,
        effort: String,
        reason: String,
    },
    Settings(connection::Form),
    Render(super::render::RenderDialog),
}

impl Dialog {
    pub(super) fn activity(social: bool) -> Self {
        Self::Activity {
            social,
            text: String::new(),
            edition: None,
            roster: Default::default(),
            sources: SourceFiles::default(),
            retry: None,
        }
    }

    pub(super) fn from_edition(reference: &str, title: &str, issuer: &str) -> Self {
        let mut dialog = Self::activity(false);
        if let Self::Activity { edition, .. } = &mut dialog {
            *edition = Some(SourceEdition {
                reference: reference.into(),
                title: title.into(),
                issuer: issuer.into(),
            });
        }
        dialog
    }

    pub(super) fn persona(provider: &str) -> Self {
        Self::Persona {
            name: String::new(),
            seed: String::new(),
            provider: provider.into(),
        }
    }

    fn scroll_identity(&self) -> egui::Id {
        let id = egui::Id::new(std::mem::discriminant(self));
        match self {
            Self::Review(form) => id.with(&form.edition),
            Self::Amendment(form) => id.with(form.work()),
            Self::Reasoning {
                persona, expected, ..
            } => id.with((persona, expected)),
            Self::Participation {
                work,
                person,
                action,
                reply_to,
                ..
            } => id.with((work, person, action.title(), reply_to.as_ref().map(|r| &r.0))),
            Self::ActivityState {
                work,
                expected,
                reopen,
                ..
            } => id.with((work, expected, reopen)),
            Self::Activity { edition, .. } => id.with(edition.as_ref().map(|e| &e.reference)),
            Self::Agreement(form) => id.with(form.title()),
            _ => id,
        }
    }

    fn title(&self) -> &str {
        match self {
            Self::ActivityState { reopen: true, .. } => "Reopen activity",
            Self::ActivityState { .. } => "End activity",
            Self::Activity { social: true, .. } => "New conversation",
            Self::Activity {
                edition: Some(_), ..
            } => "New brief from edition",
            Self::Activity { .. } => "New task",
            Self::Participation { action, .. } => action.title(),
            Self::Resume(_) => "Review participation",
            Self::ResumeAll(_) => "Resume all personas",
            Self::Persona { .. } => "New persona",
            Self::Review(_) => "Review delivery",
            Self::Amendment(_) => "Amend the brief",
            Self::Reasoning { .. } => "Change reasoning settings",
            Self::Agreement(form) => form.title(),
            Self::Settings(_) => "Workspace settings",
            Self::Render(_) => "Render OpenSCAD project",
        }
    }

    fn chrome(&self, pal: theme::Palette) -> ModalChrome {
        match self {
            Self::Settings(_) => ModalChrome {
                window_id: "studio-workspace-settings",
                category: "STUDIO",
                icon: Some(Icon::Settings),
                accent: theme::ACCENT,
                default_w: 520.0_f32,
                default_h: 680.0_f32,
            },
            Self::Activity { social: true, .. } => ModalChrome {
                window_id: "studio-invitation",
                category: "CONVERSATION",
                icon: Some(Icon::Conversation),
                accent: TEAL,
                default_w: 560.0_f32,
                default_h: 600.0_f32,
            },
            Self::Activity {
                edition: Some(_), ..
            } => ModalChrome {
                window_id: "studio-invitation",
                category: "EDITION BRIEF",
                icon: Some(Icon::Files),
                accent: theme::ACCENT,
                default_w: 560.0_f32,
                default_h: 620.0_f32,
            },
            Self::Activity { .. } => ModalChrome {
                window_id: "studio-invitation",
                category: "BRIEF",
                icon: Some(Icon::Task),
                accent: theme::ACCENT,
                default_w: 560.0_f32,
                default_h: 610.0_f32,
            },
            Self::Participation {
                action: Action::Message,
                ..
            } => ModalChrome {
                window_id: "studio-message",
                category: "MESSAGE",
                icon: Some(Icon::Conversation),
                accent: TEAL,
                default_w: 520.0_f32,
                default_h: 470.0_f32,
            },
            Self::Participation {
                action: Action::Invite,
                ..
            } => ModalChrome {
                window_id: "studio-invite",
                category: "INVITATION",
                icon: Some(Icon::Activity),
                accent: theme::ACCENT,
                default_w: 510.0_f32,
                default_h: 430.0_f32,
            },
            Self::Resume(_) => ModalChrome {
                window_id: "studio-participation-choice",
                category: "CONTROL",
                icon: Some(Icon::Sessions),
                accent: pal.amber,
                default_w: 520.0_f32,
                default_h: 500.0_f32,
            },
            Self::ResumeAll(_) => ModalChrome {
                window_id: "studio-resume-all",
                category: "CONTROL",
                icon: Some(Icon::Refresh),
                accent: pal.amber,
                default_w: 520.0_f32,
                default_h: 500.0_f32,
            },
            Self::Persona { name, .. } => ModalChrome {
                window_id: "studio-new-persona",
                category: "ENSEMBLE",
                icon: None,
                accent: if name.trim().is_empty() {
                    PURPLE
                } else {
                    persona_color(name.trim())
                },
                default_w: 530.0_f32,
                default_h: 540.0_f32,
            },
            Self::ActivityState { reopen, .. } => ModalChrome {
                window_id: "studio-activity-state",
                category: "LIFECYCLE",
                icon: Some(Icon::Activity),
                accent: if *reopen { theme::GREEN } else { theme::ACCENT },
                default_w: 510.0_f32,
                default_h: 450.0_f32,
            },
            Self::Review(_) => ModalChrome {
                window_id: "studio-delivery-review",
                category: "DELIVERY",
                icon: Some(Icon::Files),
                accent: theme::GREEN,
                default_w: 540.0_f32,
                default_h: 580.0_f32,
            },
            Self::Amendment(_) => ModalChrome {
                window_id: "studio-amendment",
                category: "BRIEF",
                icon: Some(Icon::Task),
                accent: theme::ACCENT,
                default_w: 540.0_f32,
                default_h: 580.0_f32,
            },
            Self::Reasoning { persona, .. } => ModalChrome {
                window_id: "studio-reasoning",
                category: "MODEL",
                icon: None,
                accent: persona_color(persona),
                default_w: 500.0_f32,
                default_h: 470.0_f32,
            },
            Self::Agreement(_) => ModalChrome {
                window_id: "studio-agreement",
                category: "AGREEMENT",
                icon: Some(Icon::Task),
                accent: TEAL,
                default_w: 540.0_f32,
                default_h: 580.0_f32,
            },
            Self::Render(_) => ModalChrome {
                window_id: "studio-render",
                category: "RENDER",
                icon: Some(Icon::Files),
                accent: PURPLE,
                default_w: 530.0_f32,
                default_h: 560.0_f32,
            },
        }
    }
}

// Same submission, same receipt. Changes to the terms, verdict or other
// submitted contents are a new intent, even while the form stays open.
fn request_key(
    prefix: &str,
    command: &Command,
    prior: &mut Option<(String, String)>,
) -> ai_personas::neural::Result<String> {
    let hash = ai_personas::store::sha256_bytes(&serde_json::to_vec(command)?);
    if let Some((_, key)) = prior.as_ref().filter(|(old, _)| old == &hash) {
        return Ok(key.clone());
    }
    let key = ai_personas::neural::id(prefix)?;
    *prior = Some((hash, key.clone()));
    Ok(key)
}

const SUBMIT_SHORTCUT: egui::KeyboardShortcut =
    egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, egui::Key::Enter);

fn consume_submit_shortcut(ui: &Ui, app: &App, enabled: bool) -> bool {
    enabled
        && ui.is_enabled()
        && !app.workspace_find.open
        && !egui::Popup::is_any_open(ui.ctx())
        && ui.ctx().memory(|m| m.top_modal_layer().is_none())
        && ui.input_mut(|i| i.consume_shortcut(&SUBMIT_SHORTCUT))
}

fn multiline(ui: &mut Ui, value: &mut String, hint: &str) {
    ui.add(
        egui::TextEdit::multiline(value)
            .hint_text(hint)
            .desired_rows(4)
            .desired_width(f32::INFINITY),
    );
}

/// Human operator emblem strictly using `Icon::People` inside a studio squircle housing.
fn human_crest(ui: &mut Ui, size: f32) {
    let p = theme::palette(ui);
    let (rect, _) = ui.allocate_exact_size(egui::Vec2::splat(size), egui::Sense::hover());
    let radius = (size * 0.24_f32).round().clamp(3.0_f32, 8.0_f32) as u8;
    ui.painter().rect_filled(rect, radius, p.header);
    ui.painter().rect_stroke(
        rect,
        radius,
        Stroke::new(0.85_f32, p.border),
        egui::StrokeKind::Inside,
    );
    theme::paint_icon(
        ui.painter(),
        rect.shrink((size * 0.22_f32).max(2.5_f32)),
        Icon::People,
        p.muted,
    );
}

/// Crisp tracked monospace micro-badge with WCAG AA ink in both Dark Graphite and Light Paper.
fn modal_pill(ui: &mut Ui, text: &str, tone: Color32) {
    let p = theme::palette(ui);
    let dark = ui.visuals().dark_mode;
    let tint = p.ink(tone);
    let fill = tint.gamma_multiply(if dark { 0.12_f32 } else { 0.09_f32 });
    let ink = p.ink_on(tone, fill);
    egui::Frame::new()
        .fill(fill)
        .stroke(Stroke::new(0.75_f32, tint.gamma_multiply(0.36_f32)))
        .inner_margin(egui::Margin::symmetric(5, 1))
        .corner_radius(4)
        .show(ui, |ui| {
            ui.label(
                RichText::new(text)
                    .monospace()
                    .size(10.0_f32)
                    .extra_letter_spacing(0.4_f32)
                    .color(ink),
            );
        });
}

/// Tactile modal close button with `>= 3:1` boundary, explicit accessible name,
/// and high-contrast inset keyboard focus ring inside its existing bounds.
fn modal_close_button(ui: &mut Ui, label: &str) -> bool {
    let p = theme::palette(ui);
    let dark = ui.visuals().dark_mode;
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(24.0_f32, 22.0_f32), egui::Sense::click());
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), label)
    });
    if ui.is_rect_visible(rect) {
        let hovered = response.hovered();
        let pressed = response.is_pointer_button_down_on();
        let focused = response.has_focus();
        let fill = if pressed {
            p.selection
        } else if hovered || focused {
            p.hover
        } else {
            p.field
        };
        let border = if focused || pressed {
            Stroke::new(1.5_f32, p.accent)
        } else if hovered {
            Stroke::new(1.0_f32, p.muted)
        } else {
            Stroke::new(
                1.0_f32,
                p.border
                    .lerp_to_gamma(p.muted, if dark { 0.55_f32 } else { 0.65_f32 }),
            )
        };
        ui.painter().rect_filled(rect, 5, fill);
        ui.painter()
            .rect_stroke(rect, 5, border, egui::StrokeKind::Inside);
        ui.painter().text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            "×",
            egui::FontId::proportional(15.0_f32),
            p.text,
        );
    }
    response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(format!("{label} (Esc)"))
        .clicked()
}

/// Recessed Blender Studio section plate with subtle specular sheen and optional accent hairline.
fn modal_plate(ui: &mut Ui, accent: Option<Color32>, body: impl FnOnce(&mut Ui)) {
    let p = theme::palette(ui);
    let dark = ui.visuals().dark_mode;
    let resp = egui::Frame::new()
        .fill(p.field)
        .stroke(Stroke::new(0.85_f32, p.border))
        .corner_radius(6)
        .inner_margin(egui::Margin::symmetric(10, 8))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            body(ui);
        });
    design::specimen_card_chrome(ui.painter(), resp.response.rect, 6.0_f32, accent, p, dark);
}

/// Tinted inline alert / warning plate with guaranteed WCAG AA contrast in both themes.
fn modal_notice(ui: &mut Ui, tone: Color32, text: &str) {
    let p = theme::palette(ui);
    let dark = ui.visuals().dark_mode;
    let tint = p.ink(tone);
    let fill = tint.gamma_multiply(if dark { 0.11_f32 } else { 0.08_f32 });
    let ink = p.ink_on(tone, fill);
    egui::Frame::new()
        .fill(fill)
        .stroke(Stroke::new(0.8_f32, tint.gamma_multiply(0.42_f32)))
        .corner_radius(6)
        .inner_margin(egui::Margin::symmetric(9, 6))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.add(
                egui::Label::new(
                    RichText::new(text)
                        .size(theme::SMALL_TEXT)
                        .color(ink),
                )
                .wrap(),
            );
        });
}

fn dialog_contents(
    ui: &mut Ui,
    scroll: bool,
    identity: egui::Id,
    fresh: bool,
    max_height: f32,
    show: impl FnOnce(&mut Ui),
) {
    if scroll {
        let mut area = egui::ScrollArea::vertical().id_salt(identity);
        if fresh {
            area = area.vertical_scroll_offset(0.0_f32);
        }
        area.max_height(max_height.max(80.0_f32))
            .auto_shrink([false, true])
            .show(ui, |ui| {
                show(ui);
                ui.add_space(6.0_f32);
            });
    } else {
        show(ui);
    }
}

impl App {
    pub(super) fn open_workspace_settings(&mut self) {
        if self.dialog.is_none() {
            self.dialog = Some(Dialog::Settings(connection::Form::new(self)));
        } else if !matches!(self.dialog, Some(Dialog::Settings(_))) {
            self.notice = "Close the current form before opening settings. To keep the draft, open another operator desk from + New.".into();
        }
    }

    pub(super) fn resume_all_button(&self, ui: &mut Ui) -> bool {
        let open = self
            .records("work")
            .iter()
            .any(|r| r["body"]["id"] == self.work && r["body"]["phase"] == "open");
        let available = open && resume::any_available(self);
        ui.add_enabled(
            available && !self.busy && self.dialog.is_none(),
            egui::Button::new("Resume all…"),
        )
        .on_hover_text(
            "Review everyone waiting or stopped in this activity before requesting new decisions.",
        )
        .on_disabled_hover_text(if available {
            "Finish the current action or close its form first."
        } else {
            "No waiting or stopped participants are available to resume in this activity."
        })
        .clicked()
    }

    pub(super) fn review_resume_all(&mut self) {
        self.error = None;
        self.dialog = Some(Dialog::ResumeAll(resume_all::Form::open(self)));
    }

    pub(super) fn resume_dialog(&self) -> Dialog {
        Dialog::Resume(resume::Form::new(self))
    }

    pub(super) fn review_continuation(&mut self, choice: resume::Choice) -> bool {
        if self.dialog.is_some() || self.busy {
            return false;
        }
        if let Some(form) = resume::Form::review(self, choice) {
            self.error = None;
            self.dialog = Some(Dialog::Resume(form));
            true
        } else {
            self.notice = "The selected participation changed. Nothing was requested.".into();
            false
        }
    }

    pub(super) fn amend_brief(&mut self) {
        if let Some(form) = amendment::Form::open(self) {
            self.dialog = Some(Dialog::Amendment(form));
            self.error = None;
        } else {
            self.error = Some("No current open brief is available for this activity.".into());
        }
    }

    fn can_address(&self, work: &str, action: Action, id: &str) -> bool {
        let member = self
            .records("participation")
            .iter()
            .map(|r| &r["body"])
            .find(|p| p["work"] == work && p["persona"] == id);
        match action {
            Action::Invite => member.is_none_or(|p| {
                p["declined"] == true
                    || p["departure"].is_string()
                    || p["closed_by_activity"].is_string()
            }),
            Action::Message => member.is_some(),
        }
    }

    pub(super) fn participation_dialog(&self, action: Action) -> Dialog {
        // Pick a starting address once. A live refresh may disable the draft,
        // but must not decide that its text or attachments are for somebody else.
        let person = self
            .records("personas")
            .iter()
            .map(|r| s(&r["body"], "id"))
            .filter(|id| self.can_address(&self.work, action, id))
            .min_by_key(|id| *id != self.persona)
            .unwrap_or_default()
            .to_owned();
        Dialog::Participation {
            work: self.work.clone(),
            title: self.task_title().into(),
            action,
            person,
            text: String::new(),
            reply_to: None,
            sources: SourceFiles::default(),
        }
    }

    pub(super) fn delivery_review(&mut self, ui: &mut Ui, delivery: &Value) {
        let r = &delivery["reference"];
        if let (Some(id), Some(revision)) = (r["id"].as_str(), r["revision"].as_i64()) {
            self.review_controls(
                ui,
                &format!("delivery:{id}@{revision}"),
                s(&delivery["body"], "title"),
            );
        }
    }

    pub(super) fn review_controls(&mut self, ui: &mut Ui, reference: &str, title: &str) {
        let basis = &self.snapshot.status["delivery_mandates"][reference];
        if basis["same_revision"] == false {
            ui.small("The brief changed after this delivery.")
                .on_hover_text(format!(
                    "Delivered under {}\nCurrent brief {}",
                    s(basis, "delivered_under"),
                    s(basis, "current_brief")
                ));
        }
        let review = &self.snapshot.status["delivery_reviews"][reference];
        if edition_review::summary(ui, review) {
            ui.add(egui::Label::new(s(review, "reason")).wrap());
        } else {
            ui.small("No operator review recorded");
        }
        let history = if review["decision_count"].as_u64().unwrap_or(0) > 0 {
            "Decisions & findings…"
        } else {
            "Package findings…"
        };
        if ui.small_button(history).clicked() {
            self.package_reviews
                .open(ui.ctx(), &self.root, &self.work, Some(reference));
        }
        if ui.small_button("Review delivery…").clicked() {
            if let Some(form) = edition_review::Form::open(self, reference, title) {
                self.error = None;
                self.dialog = Some(Dialog::Review(form));
            } else {
                self.error =
                    Some("The issuing or current brief is unavailable for this edition.".into());
            }
        }
    }

    pub(super) fn dialogs(&mut self, ctx: &egui::Context) {
        let Some(mut draft) = self.dialog.take() else {
            self.dialog_scroll_identity = None;
            return;
        };
        let scroll_identity = draft.scroll_identity();
        let fresh = self.dialog_scroll_identity != Some(scroll_identity);
        self.dialog_scroll_identity = Some(scroll_identity);
        let mut open = true;
        let mut close_clicked = false;
        let mut command = None;
        let mut start_workspace = false;
        let popup_open_before = egui::Popup::is_any_open(ctx);

        let dark = ctx.style().visuals.dark_mode;
        let pal = theme::Palette::new(dark);
        let chrome = draft.chrome(pal);
        let bounds = ctx.content_rect();
        let invitation = matches!(draft, Dialog::Activity { .. });
        // Invitation owns its normal-height body scrolling; other forms must
        // remain scrollable even when a draft grows after the window opens.
        let scroll = !invitation || bounds.height() < 370.0_f32;
        let max_w = (bounds.width() - 48.0_f32).max(1.0_f32);
        let max_content_h = (bounds.height() - 112.0_f32).max(120.0_f32);
        let scroll_max_h = (max_content_h - 54.0_f32).max(80.0_f32);
        let initial_w = chrome.default_w.min(max_w);
        let initial_h = chrome.default_h.min(max_content_h);

        let title: String = if max_w < 360.0_f32 {
            match &draft {
                Dialog::Settings(_) => "Settings",
                Dialog::Reasoning { .. } => "Reasoning",
                Dialog::Resume(_) => "Participation",
                Dialog::ResumeAll(_) => "Resume all",
                Dialog::Review(_) => "Review",
                Dialog::Agreement(_) => "Agreement",
                Dialog::Activity { social: true, .. } => "Conversation",
                Dialog::Participation {
                    action: Action::Message,
                    ..
                } => "Message",
                Dialog::Amendment(_) => "Amend brief",
                Dialog::Participation {
                    action: Action::Invite,
                    ..
                } => "Invite",
                Dialog::Activity {
                    edition: Some(_), ..
                } => "New brief",
                Dialog::Render(_) => "Render project",
                _ => draft.title(),
            }
        } else {
            draft.title()
        }
        .to_owned();

        let modal_frame = egui::Frame::new()
            .fill(pal.panel)
            .stroke(Stroke::new(
                1.0_f32,
                pal.border.lerp_to_gamma(pal.muted, 0.25_f32),
            ))
            .corner_radius(egui::CornerRadius::same(9))
            .inner_margin(egui::Margin::same(12))
            .shadow(egui::Shadow {
                offset: [0, 8],
                blur: 24,
                spread: 0,
                color: Color32::from_black_alpha(if dark { 140 } else { 48 }),
            });

        egui::Window::new(title.as_str())
            .id(egui::Id::new(chrome.window_id))
            .title_bar(false)
            .frame(modal_frame)
            .constrain_to(bounds)
            .min_width(1.0_f32)
            .max_size(egui::vec2(max_w, max_content_h))
            .default_pos(bounds.center() - egui::vec2(initial_w, initial_h) * 0.5_f32)
            .default_width(initial_w)
            .default_height(initial_h)
            .resizable(true)
            .show(ctx, |ui| {
                let p = theme::palette(ui);
                let wf = (!self.work.is_empty()).then_some(self.work.as_str());
                let show_badge = ui.available_width() >= 270.0_f32;
                let hdr = egui::Frame::new()
                    .fill(p.header)
                    .stroke(Stroke::new(0.85_f32, p.border))
                    .corner_radius(6)
                    .inner_margin(egui::Margin::symmetric(10, 6))
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 7.0_f32;
                            match &draft {
                                Dialog::Reasoning { persona, .. } => {
                                    let (sig_rect, _) = ui.allocate_exact_size(
                                        egui::Vec2::splat(20.0_f32),
                                        egui::Sense::hover(),
                                    );
                                    self.paint_persona_sigil(ui, sig_rect, persona, wf);
                                }
                                Dialog::Persona { name, .. } => {
                                    let (sig_rect, _) = ui.allocate_exact_size(
                                        egui::Vec2::splat(20.0_f32),
                                        egui::Sense::hover(),
                                    );
                                    let seed_key = if name.trim().is_empty() {
                                        "new-persona"
                                    } else {
                                        name.trim()
                                    };
                                    let spec = design::PersonaSigilSpec::seeded(seed_key);
                                    design::persona_sigil(
                                        ui,
                                        sig_rect,
                                        seed_key,
                                        chrome.accent,
                                        &spec,
                                    );
                                }
                                _ => {
                                    if let Some(icon) = chrome.icon {
                                        theme::glyph(ui, icon, p.ink(chrome.accent));
                                    }
                                }
                            }
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if modal_close_button(ui, &format!("Close {title}")) {
                                        close_clicked = true;
                                    }
                                    if show_badge {
                                        modal_pill(ui, chrome.category, chrome.accent);
                                    }
                                    ui.with_layout(
                                        egui::Layout::left_to_right(egui::Align::Center),
                                        |ui| {
                                            ui.add(
                                                egui::Label::new(
                                                    RichText::new(title.as_str())
                                                        .size(15.0_f32)
                                                        .strong()
                                                        .color(p.text),
                                                )
                                                .truncate(),
                                            )
                                            .on_hover_text(title.as_str());
                                        },
                                    );
                                },
                            );
                        });
                    });
                design::specimen_card_chrome(
                    ui.painter(),
                    hdr.response.rect,
                    6.0_f32,
                    Some(chrome.accent),
                    p,
                    dark,
                );
                ui.add_space(8.0_f32);

                dialog_contents(ui, scroll, scroll_identity, fresh, scroll_max_h, |ui| {
                    if let Dialog::Settings(form) = &mut draft {
                        command = self.workspace_settings(ui, ctx, form);
                    } else {
                        ui.add_enabled_ui(!self.busy, |ui| match &mut draft {
                        Dialog::Activity {
                            social,
                            text,
                            roster,
                            sources,
                            edition,
                            ..
                        } => {
                            if let Some(start) = invitation::form(
                                self,
                                ui,
                                *social,
                                text,
                                roster,
                                sources,
                                edition.as_ref(),
                            ) {
                                start_workspace = start;
                                let invite = roster.selected.iter().cloned().collect();
                                command = Some(if *social {
                                    Command::Social {
                                        topic: text.clone(),
                                        invite,
                                        files: InputFiles::from(sources.files.clone()),
                                    }
                                } else {
                                    Command::Request {
                                        need: text.clone(),
                                        from_edition: edition
                                            .as_ref()
                                            .map(|source| source.reference.clone()),
                                        invite,
                                        files: InputFiles::from(sources.files.clone()),
                                    }
                                });
                            }
                        }
                        Dialog::Persona {
                            name,
                            seed,
                            provider,
                        } => {
                            let preview_key = if name.trim().is_empty() {
                                "new-persona"
                            } else {
                                name.trim()
                            };
                            let preview_hue = if name.trim().is_empty() {
                                PURPLE
                            } else {
                                persona_color(preview_key)
                            };
                            modal_plate(ui, Some(preview_hue), |ui| {
                                let p = theme::palette(ui);
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 10.0_f32;
                                    let (sig_rect, _) = ui.allocate_exact_size(
                                        egui::Vec2::splat(34.0_f32),
                                        egui::Sense::hover(),
                                    );
                                    let spec = design::PersonaSigilSpec::seeded(preview_key);
                                    design::persona_sigil(
                                        ui,
                                        sig_rect,
                                        preview_key,
                                        preview_hue,
                                        &spec,
                                    );
                                    ui.vertical(|ui| {
                                        ui.spacing_mut().item_spacing.y = 2.0_f32;
                                        ui.label(
                                            RichText::new(if name.trim().is_empty() {
                                                "Untitled persona"
                                            } else {
                                                name.trim()
                                            })
                                            .size(15.0_f32)
                                            .strong()
                                            .color(if name.trim().is_empty() {
                                                p.muted
                                            } else {
                                                p.ink(preview_hue)
                                            }),
                                        );
                                        ui.label(
                                            RichText::new(
                                                "Seed crystal preview · evolves with character traits and epochs",
                                            )
                                            .size(11.5_f32)
                                            .color(p.muted),
                                        );
                                    });
                                });
                            });
                            ui.add_space(6.0_f32);
                            let name_label = ui.strong("Persona name");
                            ui.add(
                                egui::TextEdit::singleline(name)
                                    .hint_text("Name this persona…")
                                    .desired_width(f32::INFINITY),
                            )
                            .labelled_by(name_label.id);
                            ui.add_space(5.0_f32);
                            let char_label = ui.strong("Starting character");
                            ui.add(
                                egui::TextEdit::multiline(seed)
                                    .hint_text(
                                        "Describe their traits, temperament, voice, and behavioral tendencies…",
                                    )
                                    .desired_rows(4)
                                    .desired_width(f32::INFINITY),
                            )
                            .labelled_by(char_label.id);
                            ui.add_space(5.0_f32);
                            ui.strong("Use the provider settings of");
                            let has_provider = self.choose_person(ui, provider, None, |_| true);
                            if let Some(person) = self
                                .records("personas")
                                .iter()
                                .find(|p| p["body"]["id"] == *provider)
                            {
                                let settings = &person["body"]["provider"];
                                let model = s(settings, "model");
                                let effort = s(settings, "effort");
                                let route = match s(settings, "mode") {
                                    "chatgpt_oauth" => "ChatGPT OAuth",
                                    "siwc_oauth" => "OpenAI OAuth",
                                    "platform_api_key" => "OpenAI API key",
                                    _ => "",
                                };
                                if !model.is_empty() || !effort.is_empty() || !route.is_empty() {
                                    let p = theme::palette(ui);
                                    ui.add_space(2.0_f32);
                                    ui.horizontal_wrapped(|ui| {
                                        if !model.is_empty() {
                                            modal_pill(ui, model, TEAL);
                                        }
                                        if !effort.is_empty() {
                                            modal_pill(ui, &format!("{effort} reasoning"), p.amber);
                                        }
                                        if !route.is_empty() {
                                            ui.label(
                                                RichText::new(route)
                                                    .size(11.5_f32)
                                                    .color(p.muted),
                                            );
                                        }
                                    });
                                }
                            }
                            ui.add_space(8.0_f32);
                            if ui
                                .add_enabled(
                                    !name.trim().is_empty()
                                        && !seed.trim().is_empty()
                                        && has_provider,
                                    theme::primary("Create persona"),
                                )
                                .clicked()
                            {
                                command = Some(Command::AddPersona {
                                    id: None,
                                    label: name.clone(),
                                    seed: seed.clone(),
                                    provider_from: provider.clone(),
                                });
                            }
                        }
                        Dialog::ActivityState {
                            work,
                            expected,
                            reopen,
                            reason,
                        } => {
                            let activity_name = self.work_name(work);
                            let tone = if *reopen {
                                theme::GREEN
                            } else {
                                theme::ACCENT
                            };
                            modal_plate(ui, Some(tone), |ui| {
                                let p = theme::palette(ui);
                                if !activity_name.is_empty() && activity_name != *work {
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(home::short_text(&activity_name, 80))
                                                .strong()
                                                .color(p.text),
                                        )
                                        .wrap(),
                                    )
                                    .on_hover_text(&activity_name);
                                    ui.add_space(3.0_f32);
                                }
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(if *reopen {
                                            "Reopening allows fresh invitations. Each participant chooses whether to return."
                                        } else {
                                            "Ending this activity closes participation and releases unfinished outcomes. The closure records remaining duties and outstanding effects."
                                        })
                                        .size(theme::SMALL_TEXT)
                                        .color(p.muted),
                                    )
                                    .wrap(),
                                );
                                if !expected.trim().is_empty() {
                                    let basis = expected
                                        .rsplit_once('@')
                                        .map(|(_, rev)| rev.trim())
                                        .filter(|rev| !rev.is_empty())
                                        .map_or_else(
                                            || "current brief".to_owned(),
                                            |rev| format!("brief {rev}"),
                                        );
                                    ui.add_space(4.0_f32);
                                    ui.horizontal_wrapped(|ui| {
                                        modal_pill(ui, &basis, tone);
                                    })
                                    .response
                                    .on_hover_text(expected.as_str());
                                }
                            });
                            if !*reopen {
                                ui.add_space(4.0_f32);
                                self.responsibilities.closing_outside(ui, work);
                            }
                            ui.add_space(6.0_f32);
                            ui.strong("Reason");
                            multiline(ui, reason, "Reason for this change…");
                            ui.add_space(6.0_f32);
                            if ui
                                .add_enabled(
                                    !reason.trim().is_empty(),
                                    theme::primary(if *reopen {
                                        "Reopen activity"
                                    } else {
                                        "End activity"
                                    }),
                                )
                                .clicked()
                            {
                                command = Some(if *reopen {
                                    Command::Reopen {
                                        work: work.clone(),
                                        reason: reason.clone(),
                                        expected: Some(expected.clone()),
                                    }
                                } else {
                                    Command::Dissolve {
                                        work: work.clone(),
                                        reason: reason.clone(),
                                        expected: Some(expected.clone()),
                                    }
                                });
                            }
                        }
                        Dialog::Participation {
                            work,
                            title,
                            action,
                            person,
                            text,
                            reply_to,
                            sources,
                        } => {
                            let tone = match action {
                                Action::Message => TEAL,
                                Action::Invite => theme::ACCENT,
                            };
                            modal_plate(ui, Some(tone), |ui| {
                                let p = theme::palette(ui);
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(title.as_str()).strong().color(p.text),
                                    )
                                    .wrap(),
                                );
                                ui.add_space(3.0_f32);
                                ui.horizontal_wrapped(|ui| {
                                    ui.spacing_mut().item_spacing.x = 6.0_f32;
                                    human_crest(ui, 18.0_f32);
                                    ui.label(
                                        RichText::new(format!("Writing as {}", self.operator))
                                            .size(theme::SMALL_TEXT)
                                            .color(p.muted),
                                    );
                                    modal_pill(ui, "OPERATOR", theme::ACCENT);
                                });
                            });
                            ui.add_space(6.0_f32);
                            let mut address_valid = true;
                            if let Some((_, quote)) = reply_to.as_ref() {
                                let p = theme::palette(ui);
                                let recipient_label = self.label(person);
                                let is_ai = self.is_persona(person);
                                let recipient_color = if is_ai {
                                    p.ink(persona_color(person))
                                } else {
                                    p.text
                                };
                                modal_plate(
                                    ui,
                                    if is_ai {
                                        Some(persona_color(person))
                                    } else {
                                        None
                                    },
                                    |ui| {
                                        ui.horizontal_wrapped(|ui| {
                                            ui.spacing_mut().item_spacing.x = 7.0_f32;
                                            if is_ai {
                                                let (sig_rect, _) = ui.allocate_exact_size(
                                                    egui::Vec2::splat(22.0_f32),
                                                    egui::Sense::hover(),
                                                );
                                                self.paint_persona_sigil(
                                                    ui,
                                                    sig_rect,
                                                    person,
                                                    Some(work.as_str()),
                                                );
                                            } else {
                                                human_crest(ui, 22.0_f32);
                                            }
                                            ui.label(
                                                RichText::new("Replying to")
                                                    .size(theme::SMALL_TEXT)
                                                    .color(p.muted),
                                            );
                                            ui.label(
                                                RichText::new(recipient_label)
                                                    .strong()
                                                    .color(recipient_color),
                                            );
                                        });
                                        if !quote.trim().is_empty() {
                                            ui.add_space(4.0_f32);
                                            ui.add(
                                                egui::Label::new(
                                                    RichText::new(quote.as_str())
                                                        .italics()
                                                        .size(theme::SMALL_TEXT)
                                                        .color(p.muted),
                                                )
                                                .wrap(),
                                            );
                                        }
                                    },
                                );
                            } else {
                                ui.label(design::caption(
                                    match action {
                                        Action::Message => "Recipient persona",
                                        Action::Invite => "Persona to invite",
                                    },
                                    theme::palette(ui).muted,
                                ));
                                address_valid = self.choose_person(
                                    ui,
                                    person,
                                    Some(work.as_str()),
                                    |id| self.can_address(work, *action, id),
                                );
                            }
                            ui.add_space(6.0_f32);
                            let (hint, label) = match action {
                                Action::Message => {
                                    ("Write a message or attach a file…", "Send message")
                                }
                                Action::Invite => (
                                    "What would you like to invite them to consider?",
                                    "Send invitation",
                                ),
                            };
                            let can_submit_shortcut = !sources.picker.busy()
                                && (!text.trim().is_empty()
                                    || (*action == Action::Message && !sources.files.is_empty()))
                                && address_valid
                                && !person.is_empty();
                            let shortcut_submit =
                                consume_submit_shortcut(ui, self, can_submit_shortcut);
                            multiline(ui, text, hint);
                            if *action == Action::Message {
                                sources.picker.show(ui, &mut sources.files);
                            }
                            ui.add_space(6.0_f32);
                            let enabled = !sources.picker.busy()
                                && (!text.trim().is_empty()
                                    || (*action == Action::Message && !sources.files.is_empty()))
                                && address_valid
                                && !person.is_empty();
                            let clicked = ui
                                .horizontal_wrapped(|ui| {
                                    let pressed = ui
                                        .add_enabled(enabled, theme::primary(label))
                                        .clicked();
                                    let p = theme::palette(ui);
                                    ui.label(
                                        RichText::new(format!(
                                            "{} to send",
                                            ui.ctx().format_shortcut(&SUBMIT_SHORTCUT)
                                        ))
                                        .size(11.0_f32)
                                        .color(p.muted),
                                    );
                                    pressed
                                })
                                .inner;
                            if shortcut_submit || clicked {
                                command = Some(match action {
                                    Action::Message => Command::Message {
                                        work: work.clone(),
                                        persona: person.clone(),
                                        text: text.clone(),
                                        reply_to: reply_to
                                            .as_ref()
                                            .map(|(reference, _)| reference.clone()),
                                        delivery: None,
                                        files: InputFiles::from(sources.files.clone()),
                                    },
                                    Action::Invite => Command::Invite {
                                        work: work.clone(),
                                        persona: person.clone(),
                                        reason: text.clone(),
                                    },
                                });
                            }
                        }
                        Dialog::Review(form) => command = form.show(ui, self),
                        Dialog::Amendment(form) => command = form.show(ui, self),
                        Dialog::Reasoning {
                            persona,
                            expected,
                            model,
                            effort,
                            reason,
                        } => {
                            let wf = (!self.work.is_empty()).then_some(self.work.as_str());
                            let hue = persona_color(persona);
                            let person_label = self.label(persona).to_owned();
                            modal_plate(ui, Some(hue), |ui| {
                                let p = theme::palette(ui);
                                ui.horizontal_wrapped(|ui| {
                                    ui.spacing_mut().item_spacing.x = 9.0_f32;
                                    let (sig_rect, _) = ui.allocate_exact_size(
                                        egui::Vec2::splat(28.0_f32),
                                        egui::Sense::hover(),
                                    );
                                    self.paint_persona_sigil(ui, sig_rect, persona, wf);
                                    ui.vertical(|ui| {
                                        ui.spacing_mut().item_spacing.y = 1.0_f32;
                                        ui.label(
                                            RichText::new(&person_label)
                                                .size(16.0_f32)
                                                .strong()
                                                .color(p.ink(hue)),
                                        );
                                        ui.label(
                                            RichText::new(persona.as_str())
                                                .monospace()
                                                .size(11.0_f32)
                                                .color(p.muted),
                                        )
                                        .on_hover_text(expected.as_str());
                                    });
                                });
                            });
                            ui.add_space(6.0_f32);
                            let model_label = ui.strong("Model ID");
                            ui.add(
                                egui::TextEdit::singleline(model)
                                    .font(egui::TextStyle::Monospace)
                                    .hint_text("Model identifier…")
                                    .desired_width(f32::INFINITY),
                            )
                            .labelled_by(model_label.id);
                            ui.add_space(4.0_f32);
                            let effort_label = ui.strong("Reasoning effort");
                            ui.add(
                                egui::TextEdit::singleline(effort)
                                    .font(egui::TextStyle::Monospace)
                                    .hint_text("low, medium, high…")
                                    .desired_width(f32::INFINITY),
                            )
                            .labelled_by(effort_label.id);
                            ui.add_space(4.0_f32);
                            ui.strong("Reason for change");
                            multiline(
                                ui,
                                reason,
                                "Why are you changing this connection setting?",
                            );
                            ui.add_space(6.0_f32);
                            if ui
                                .add_enabled(
                                    !model.trim().is_empty()
                                        && !effort.trim().is_empty()
                                        && !reason.trim().is_empty(),
                                    theme::primary("Save reasoning settings"),
                                )
                                .clicked()
                            {
                                command = Some(Command::Configure {
                                    persona: persona.clone(),
                                    model: Some(model.trim().into()),
                                    effort: Some(effort.trim().into()),
                                    expected: Some(expected.clone()),
                                    reason: reason.clone(),
                                });
                            }
                        }
                        Dialog::Resume(form) => command = form.show(ui, self),
                        Dialog::ResumeAll(form) => command = form.show(ui, self),
                        Dialog::Agreement(form) => command = form.show(ui, self),
                        Dialog::Settings(_) => {}
                        Dialog::Render(form) => command = form.show(ui, self),
                        });
                    }
                    if self.submitting_dialog {
                        ui.add_space(6.0_f32);
                        ui.horizontal(|ui| {
                            ui.add(egui::Spinner::new().size(13.0_f32));
                            ui.label(if matches!(draft, Dialog::Render(_)) {
                                "Running compiler…"
                            } else {
                                "Saving…"
                            });
                        });
                    }
                    if let Some(error) = &self.error {
                        ui.add_space(6.0_f32);
                        modal_notice(ui, ui.visuals().error_fg_color, error.as_str());
                    }
                });
            });

        if close_clicked
            || (!self.workspace_find.open
                && !popup_open_before
                && !egui::Popup::is_any_open(ctx)
                && ctx.memory(|m| m.top_modal_layer().is_none())
                && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)))
        {
            open = false;
        }
        if open {
            let request = if let Some(submission) = &command {
                if let Dialog::Agreement(form) = &mut draft {
                    match form.request_id() {
                        Ok(id) => Some(id),
                        Err(error) => {
                            self.error = Some(error.to_string());
                            command = None;
                            None
                        }
                    }
                } else {
                    let intent = match &mut draft {
                        Dialog::Activity { retry, .. } => Some(("invitation", retry)),
                        Dialog::Review(form) => Some(("delivery-review", &mut form.retry)),
                        Dialog::Amendment(form) => Some(("amendment", &mut form.retry)),
                        _ => None,
                    };
                    if let Some((prefix, retry)) = intent {
                        match request_key(prefix, submission, retry) {
                            Ok(id) => Some(id),
                            Err(e) => {
                                self.error = Some(e.to_string());
                                command = None;
                                None
                            }
                        }
                    } else {
                        None
                    }
                }
            } else {
                None
            };
            self.dialog = Some(draft);
            if let Some(command) = command {
                self.submitting_dialog = true;
                self.dispatch(ctx, command, request, start_workspace);
            }
        } else {
            self.dialog_scroll_identity = None;
            if matches!(draft, Dialog::Settings(_)) {
                self.save_layout();
            }
        }
    }

    fn choose_person(
        &self,
        ui: &mut Ui,
        person: &mut String,
        work_filter: Option<&str>,
        include: impl Fn(&str) -> bool,
    ) -> bool {
        let choices: Vec<_> = self
            .records("personas")
            .iter()
            .map(|r| &r["body"])
            .filter(|p| include(s(p, "id")))
            .collect();
        let selected_is_persona = !person.is_empty() && self.is_persona(person);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0_f32;
            if selected_is_persona {
                let (sig_rect, _) = ui.allocate_exact_size(
                    egui::Vec2::splat(22.0_f32),
                    egui::Sense::hover(),
                );
                self.paint_persona_sigil(ui, sig_rect, person, work_filter);
            }
            let combo_width = ui
                .available_width()
                .min(ui.spacing().combo_width.max(240.0_f32));
            egui::ComboBox::from_id_salt("dialog-person")
                .width(combo_width)
                .selected_text(if person.is_empty() {
                    if choices.is_empty() {
                        "No eligible personas"
                    } else {
                        "Choose a persona…"
                    }
                } else {
                    self.label(person)
                })
                .show_ui(ui, |ui| {
                    let pal = theme::palette(ui);
                    for choice in &choices {
                        let id = s(choice, "id");
                        let label = s(choice, "label");
                        let epoch = choice["epoch"].as_u64().unwrap_or(0);
                        let selected = *person == id;
                        let ink = pal.ink(persona_color(id));
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 6.0_f32;
                            let (sig_rect, sig_resp) = ui.allocate_exact_size(
                                egui::Vec2::splat(20.0_f32),
                                egui::Sense::click(),
                            );
                            self.paint_persona_sigil(ui, sig_rect, id, work_filter);
                            let label_resp = ui.selectable_label(
                                selected,
                                RichText::new(label)
                                    .strong()
                                    .color(if selected { pal.text } else { ink }),
                            );
                            if epoch > 0 {
                                modal_pill(ui, &format!("E{epoch}"), ink);
                            }
                            if sig_resp
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .clicked()
                            {
                                *person = id.to_owned();
                                ui.close();
                            } else if label_resp.clicked() {
                                *person = id.to_owned();
                            }
                        });
                    }
                });
        });
        let eligible = choices.iter().any(|p| p["id"] == *person);
        if !eligible && !person.is_empty() {
            ui.add_space(4.0_f32);
            modal_notice(
                ui,
                ui.visuals().warn_fg_color,
                "This persona is no longer eligible. The draft has not been redirected.",
            );
        }
        eligible
    }

    fn workspace_settings(
        &mut self,
        ui: &mut Ui,
        ctx: &egui::Context,
        connection: &mut connection::Form,
    ) -> Option<Command> {
        modal_plate(ui, Some(theme::ACCENT), |ui| {
            let p = theme::palette(ui);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 7.0_f32;
                human_crest(ui, 22.0_f32);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.small_button("Open another desk…").clicked() {
                        self.operator_desk.open();
                    }
                    modal_pill(ui, "OPERATOR", theme::ACCENT);
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        ui.add(
                            egui::Label::new(
                                RichText::new(format!("Writing as {}", self.operator))
                                    .strong()
                                    .color(p.text),
                            )
                            .truncate(),
                        )
                        .on_hover_text(&self.operator);
                    });
                });
            });
            ui.add_space(2.0_f32);
            ui.label(
                RichText::new(
                    "This window keeps its operator name. Open a separate desk to work under another name.",
                )
                .size(11.5_f32)
                .color(p.muted),
            );
        });
        ui.add_space(8.0_f32);

        let command = connection.show(ui, self);
        ui.add_space(8.0_f32);

        modal_plate(ui, None, |ui| {
            let p = theme::palette(ui);
            ui.label(design::caption("Appearance & panels", p.muted));
            ui.add_space(4.0_f32);
            let dark = ui
                .horizontal_wrapped(|ui| {
                    let graphite = ui
                        .selectable_value(&mut self.layout.dark, true, "Graphite")
                        .changed();
                    let paper = ui
                        .selectable_value(&mut self.layout.dark, false, "Paper")
                        .changed();
                    graphite || paper
                })
                .inner;
            let zoom_resp = ui.add(
                egui::Slider::new(&mut self.layout.scale, theme::MIN_ZOOM..=theme::MAX_ZOOM)
                    .text(if ui.available_width() < 360.0_f32 {
                        "Scale"
                    } else {
                        "Interface scale"
                    })
                    .step_by(0.05_f64),
            );
            let zoom_changed = zoom_resp.changed();
            if dark || zoom_changed {
                theme::apply(ctx, self.layout.dark, self.layout.scale);
            }
            if dark || zoom_resp.drag_stopped() || (zoom_changed && !zoom_resp.dragged()) {
                self.save_layout();
            }
            ui.add_space(4.0_f32);
            ui.horizontal_wrapped(|ui| {
                ui.checkbox(&mut self.layout.inspector, "Inspector");
                ui.checkbox(&mut self.layout.activity, "Activity dock");
                ui.add_space(6.0_f32);
                if ui.small_button("Reset layout").clicked() {
                    self.layout = Layout::default();
                    theme::apply(ctx, self.layout.dark, self.layout.scale);
                    self.save_layout();
                }
                if ui.small_button("Save layout").clicked() {
                    self.save_layout();
                    self.notice = "Workspace layout saved".into();
                }
            });
        });
        ui.add_space(8.0_f32);

        modal_plate(ui, None, |ui| {
            let p = theme::palette(ui);
            let wide = ui.available_width() >= 380.0_f32;
            if wide {
                ui.horizontal(|ui| {
                    ui.label(design::caption("Workspace location", p.muted));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .add_enabled(
                                !self.busy,
                                egui::Button::new("Back up workspace…").small(),
                            )
                            .clicked()
                        {
                            if let Some(archive) = rfd::FileDialog::new()
                                .set_title("Save workspace archive")
                                .set_file_name("personas-workspace.sqlite")
                                .save_file()
                            {
                                self.command(ctx, Command::Backup { archive });
                            }
                        }
                        if ui.small_button("Copy location").clicked() {
                            ctx.copy_text(self.root.display().to_string());
                        }
                    });
                });
            } else {
                ui.label(design::caption("Workspace location", p.muted));
                ui.horizontal_wrapped(|ui| {
                    if ui.small_button("Copy location").clicked() {
                        ctx.copy_text(self.root.display().to_string());
                    }
                    if ui
                        .add_enabled(!self.busy, egui::Button::new("Back up workspace…").small())
                        .clicked()
                    {
                        if let Some(archive) = rfd::FileDialog::new()
                            .set_title("Save workspace archive")
                            .set_file_name("personas-workspace.sqlite")
                            .save_file()
                        {
                            self.command(ctx, Command::Backup { archive });
                        }
                    }
                });
            }
            ui.add_space(3.0_f32);
            ui.add(
                egui::Label::new(
                    RichText::new(self.root.display().to_string())
                        .monospace()
                        .size(11.5_f32)
                        .color(p.muted),
                )
                .wrap(),
            );
        });
        command
    }
}
