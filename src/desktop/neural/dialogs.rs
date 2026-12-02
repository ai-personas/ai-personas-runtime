use super::*;
use ai_personas::neural::input_files::{CapturedFile, InputFiles};
mod amendment;
mod invitation;
mod connection;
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

pub(super) enum Dialog {
    Resume(resume::Form),
    ResumeAll(resume_all::Form),
    Amendment(amendment::Form),
    Agreement(agreements::Form),
    ActivityState { work: String, expected: String, reopen: bool, reason: String },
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
            *edition = Some(SourceEdition { reference: reference.into(), title: title.into(), issuer: issuer.into() });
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
            Self::Reasoning { persona, expected, .. } => id.with((persona, expected)),
            Self::Participation { work, person, action, reply_to, .. } =>
                id.with((work, person, action.title(), reply_to.as_ref().map(|r| &r.0))),
            Self::ActivityState { work, expected, reopen, .. } => id.with((work, expected, reopen)),
            Self::Activity { edition, .. } => id.with(edition.as_ref().map(|e| &e.reference)),
            Self::Agreement(form) => id.with(form.title()),
            _ => id,
        }
    }

    fn title(&self) -> &str {
        match self {
            Self::ActivityState {reopen:true,..} => "Reopen activity",
            Self::ActivityState {..} => "End activity",
            Self::Activity { social: true, .. } => "New conversation",
            Self::Activity { edition: Some(_), .. } => "New brief from edition",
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
}

// Same submission, same receipt. Changes to the terms, verdict or other
// submitted contents are a new intent, even while the form stays open.
fn request_key(prefix: &str, command: &Command, prior: &mut Option<(String, String)>) -> ai_personas::neural::Result<String> {
    let hash = ai_personas::store::sha256_bytes(&serde_json::to_vec(command)?);
    if let Some((_, key)) = prior.as_ref().filter(|(old, _)| old == &hash) { return Ok(key.clone()); }
    let key = ai_personas::neural::id(prefix)?;
    *prior = Some((hash, key.clone()));
    Ok(key)
}

fn multiline(ui: &mut Ui, value: &mut String, hint: &str) {
    ui.add(
        egui::TextEdit::multiline(value)
            .hint_text(hint)
            .desired_rows(4)
            .desired_width(f32::INFINITY),
    );
}


fn dialog_contents(ui: &mut Ui, scroll: bool, identity: egui::Id, fresh: bool, show: impl FnOnce(&mut Ui)) {
    if scroll {
        let mut area = egui::ScrollArea::vertical().id_salt(identity);
        if fresh { area = area.vertical_scroll_offset(0.0_f32); }
        area.max_height((ui.ctx().content_rect().height() - 100.0_f32).max(80.0_f32))
            .auto_shrink([false, true])
            .show(ui, show);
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
        let open = self.records("work").iter().any(|r| r["body"]["id"] == self.work && r["body"]["phase"] == "open");
        let available = open && resume::any_available(self);
        ui.add_enabled(available && !self.busy && self.dialog.is_none(), egui::Button::new("Resume all…"))
            .on_hover_text("Review everyone waiting or stopped in this activity before requesting new decisions.")
            .on_disabled_hover_text(if available { "Finish the current action or close its form first." } else { "No waiting or stopped participants are available to resume in this activity." })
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
        let member = self.records("participation").iter().map(|r| &r["body"])
            .find(|p| p["work"] == work && p["persona"] == id);
        match action {
            Action::Invite => member.is_none_or(|p| p["declined"] == true || p["departure"].is_string() || p["closed_by_activity"].is_string()),
            Action::Message => member.is_some(),
        }
    }

    pub(super) fn participation_dialog(&self, action: Action) -> Dialog {
        // Pick a starting address once. A live refresh may disable the draft,
        // but must not decide that its text or attachments are for somebody else.
        let person = self.records("personas").iter().map(|r| s(&r["body"], "id"))
            .filter(|id| self.can_address(&self.work, action, id))
            .min_by_key(|id| *id != self.persona).unwrap_or_default().to_owned();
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
                .on_hover_text(format!("Delivered under {}\nCurrent brief {}",s(basis,"delivered_under"),s(basis,"current_brief")));
        }
        let review = &self.snapshot.status["delivery_reviews"][reference];
        if edition_review::summary(ui, review) {
            ui.add(egui::Label::new(s(review, "reason")).wrap());
        } else {
            ui.small("No operator review recorded");
        }
        let history = if review["decision_count"].as_u64().unwrap_or(0) > 0 { "Decisions & findings…" } else { "Package findings…" };
        if ui.small_button(history).clicked() {
            self.package_reviews.open(ui.ctx(),&self.root,&self.work,Some(reference));
        }
        if ui.small_button("Review delivery…").clicked() {
            if let Some(form) = edition_review::Form::open(self, reference, title) {
                self.error = None;
                self.dialog = Some(Dialog::Review(form));
            } else {
                self.error = Some("The issuing or current brief is unavailable for this edition.".into());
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
        let mut command = None;
        let mut start_workspace = false;
        let invitation = matches!(draft, Dialog::Activity { .. });
        // Invitation owns its normal-height body scrolling; other forms must
        // remain scrollable even when a draft grows after the window opens.
        let scroll = !invitation || ctx.content_rect().height() < 370.0_f32;
        // Resize width excludes the frame, margins and vertical scrollbar.
        let width = (ctx.content_rect().width() - 40.0_f32).max(1.0_f32);
        let title: String = if width < 360.0_f32 {
            match &draft {
                Dialog::Settings(_) => "Settings",
                Dialog::Reasoning { .. } => "Reasoning",
                Dialog::Resume(_) => "Participation",
                Dialog::ResumeAll(_) => "Resume all",
                Dialog::Review(_) => "Review",
                Dialog::Agreement(_) => "Agreement",
                Dialog::Activity { social: true, .. } => "Conversation",
                Dialog::Participation { action: Action::Message, .. } => "Message",
                Dialog::Amendment(_) => "Amend brief",
                Dialog::Participation { action: Action::Invite, .. } => "Invite",
                Dialog::Activity { edition: Some(_), .. } => "New brief",
                Dialog::Render(_) => "Render project",
                _ => draft.title(),
            }
        } else {
            draft.title()
        }
        .to_owned();
        // Persisted dimensions were measured at the previous zoom. Clamp every
        // dialog, not only settings, so its close control stays reachable.
        let mut window = egui::Window::new(title.as_str())
            .min_width(1.0_f32)
            .max_width(width);
        if invitation {
            let bounds = ctx.content_rect();
            let initial = egui::vec2(552.0_f32.min(width), 575.0_f32.min((bounds.height() - 84.0_f32).max(64.0_f32)));
            window = window.default_pos(bounds.center() - initial * 0.5_f32).default_height(initial.y);
        }
        let is_settings = matches!(draft, Dialog::Settings(_));
        let mut close_settings = false;
        let window_id = if invitation {
            "studio-invitation"
        } else if is_settings {
            "studio-workspace-settings"
        } else if matches!(draft, Dialog::Resume(_) | Dialog::ResumeAll(_)) {
            let bounds = ctx.content_rect();
            let initial = egui::vec2(510.0_f32.min(width), 460.0_f32.min((bounds.height() - 84.0_f32).max(64.0_f32)));
            window = window.default_pos(bounds.center() - initial * 0.5_f32).default_height(initial.y);
            if matches!(draft, Dialog::ResumeAll(_)) { "studio-resume-all" } else { "studio-participation-choice" }
        } else {
            "studio-dialog"
        };
        if is_settings {
            let dark = ctx.style().visuals.dark_mode;
            let pal = theme::Palette::new(dark);
            let bounds = ctx.content_rect();
            let initial_w = 510.0_f32.min(width);
            let initial_h = 680.0_f32.min((bounds.height() - 72.0_f32).max(240.0_f32));
            let modal_frame = egui::Frame::new()
                .fill(pal.panel)
                .stroke(Stroke::new(1.0_f32, pal.border.lerp_to_gamma(pal.muted, 0.25_f32)))
                .corner_radius(egui::CornerRadius::same(9))
                .inner_margin(egui::Margin::same(12))
                .shadow(egui::Shadow {
                    offset: [0, 8],
                    blur: 24,
                    spread: 0,
                    color: Color32::from_black_alpha(if dark { 140 } else { 48 }),
                });
            window = window
                .title_bar(false)
                .frame(modal_frame)
                .default_pos(bounds.center() - egui::vec2(initial_w, initial_h) * 0.5_f32)
                .default_height(initial_h);
        } else {
            window = window.open(&mut open);
        }
        window
            .id(egui::Id::new(window_id))
            .default_width(510.0_f32.min(width))
            .resizable(true)
            .show(ctx, |ui| {
                if is_settings {
                    let p = theme::palette(ui);
                    let dark = ui.visuals().dark_mode;
                    let hdr = egui::Frame::new()
                        .fill(p.header)
                        .stroke(Stroke::new(0.85_f32, p.border))
                        .corner_radius(6)
                        .inner_margin(egui::Margin::symmetric(10, 6))
                        .show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            ui.horizontal(|ui| {
                                theme::glyph(ui, Icon::Settings, p.ink(theme::ACCENT));
                                ui.label(
                                    egui::RichText::new(title.as_str())
                                        .size(15.0_f32)
                                        .strong()
                                        .color(p.text),
                                );
                                ui.label(
                                    egui::RichText::new("STUDIO")
                                        .monospace()
                                        .size(9.5_f32)
                                        .extra_letter_spacing(1.0_f32)
                                        .color(p.muted),
                                );
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        let close_btn = egui::Button::new(
                                            egui::RichText::new("×")
                                                .size(15.0_f32)
                                                .strong()
                                                .color(p.muted),
                                        )
                                        .fill(p.field)
                                        .stroke(Stroke::new(0.8_f32, p.border))
                                        .corner_radius(5)
                                        .small();
                                        if ui
                                            .add(close_btn)
                                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                                            .on_hover_text("Close settings (Esc)")
                                            .clicked()
                                        {
                                            close_settings = true;
                                        }
                                    },
                                );
                            });
                        });
                    design::specimen_card_chrome(
                        ui.painter(),
                        hdr.response.rect,
                        6.0_f32,
                        Some(theme::ACCENT),
                        p,
                        dark,
                    );
                    ui.add_space(8.0_f32);
                }
                dialog_contents(ui, scroll, scroll_identity, fresh, |ui| {
                ui.add_enabled_ui(!self.busy, |ui| match &mut draft {
                    Dialog::Activity {
                        social,
                        text,
                        roster,
                        sources,
                        edition,
                        ..
                    } => {
                        if let Some(start) = invitation::form(self, ui, *social, text, roster, sources, edition.as_ref()) {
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
                                    from_edition: edition.as_ref().map(|source| source.reference.clone()),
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
                        let name_label = ui.strong("Persona name");
                        ui.add(
                            egui::TextEdit::singleline(name)
                                .hint_text("Name this persona…")
                                .desired_width(f32::INFINITY),
                        )
                        .labelled_by(name_label.id);
                        ui.add_space(4.0_f32);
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
                        ui.add_space(4.0_f32);
                        ui.strong("Use the provider settings of");
                        let has_provider = self.choose_person(ui, provider, |_| true);
                        if let Some(p) = self
                            .records("personas")
                            .iter()
                            .find(|p| p["body"]["id"] == *provider)
                        {
                            let settings = &p["body"]["provider"];
                            let model = s(settings, "model");
                            let effort = s(settings, "effort");
                            let summary = match (model.is_empty(), effort.is_empty()) {
                                (false, false) => format!("{model} · {effort} reasoning"),
                                (false, true) => model.to_owned(),
                                (true, false) => format!("{effort} reasoning"),
                                (true, true) => String::new(),
                            };
                            if !summary.is_empty() {
                                ui.small(summary);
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
                    Dialog::ActivityState { work, expected, reopen, reason } => {
                        let activity_name = self.work_name(work);
                        if !activity_name.is_empty() && activity_name != *work {
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(home::short_text(&activity_name, 80)).strong(),
                                )
                                .wrap(),
                            )
                            .on_hover_text(&activity_name);
                        }
                        ui.label(if *reopen {
                            "Reopening allows fresh invitations. Each participant chooses whether to return."
                        } else {
                            "Ending this activity closes participation and releases unfinished outcomes. The closure records remaining duties and outstanding effects."
                        });
                        if !*reopen {
                            self.responsibilities.closing_outside(ui, work);
                        }
                        if !expected.trim().is_empty() {
                            let basis = expected
                                .rsplit_once('@')
                                .map(|(_, rev)| rev.trim())
                                .filter(|rev| !rev.is_empty())
                                .map_or_else(
                                    || "Based on current brief".to_owned(),
                                    |rev| format!("Based on brief {rev}"),
                                );
                            ui.small(basis).on_hover_text(expected.as_str());
                        }
                        multiline(ui, reason, "Reason for this change…");
                        if ui.add_enabled(!reason.trim().is_empty(),theme::primary(if *reopen {"Reopen activity"} else {"End activity"})).clicked() {
                            command=Some(if *reopen {
                                Command::Reopen { work:work.clone(),reason:reason.clone(),expected:Some(expected.clone()) }
                            } else {
                                Command::Dissolve { work:work.clone(),reason:reason.clone(),expected:Some(expected.clone()) }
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
                        ui.strong(title.as_str());
                        let mut address_valid = true;
                        if let Some((_,quote))=reply_to.as_ref() {
                            ui.label(format!("Replying to {}",self.label(person)));
                            ui.add(egui::Label::new(egui::RichText::new(quote.as_str()).italics().weak()).wrap());
                        } else {
                            address_valid = self.choose_person(ui, person, |id| self.can_address(work, *action, id));
                        }
                        let (hint, label) = match action {
                            Action::Message => ("Write a message or attach a file…", "Send message"),
                            Action::Invite => (
                                "What would you like to invite them to consider?",
                                "Send invitation",
                            ),
                        };
                        multiline(ui, text, hint);
                        if *action == Action::Message {
                            sources.picker.show(ui, &mut sources.files);
                        }
                        let enabled = !sources.picker.busy()
                            && (!text.trim().is_empty() || (*action == Action::Message && !sources.files.is_empty()))
                            && address_valid && !person.is_empty();
                        if ui.add_enabled(enabled, theme::primary(label)).clicked() {
                            command = Some(match action {
                                Action::Message => Command::Message {
                                    work: work.clone(),
                                    persona: person.clone(),
                                    text: text.clone(),
                                    reply_to: reply_to.as_ref().map(|(reference,_)|reference.clone()),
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
                    Dialog::Reasoning { persona, expected, model, effort, reason } => {
                        ui.add(egui::Label::new(egui::RichText::new(self.label(persona)).heading()).wrap());
                        ui.label("Model ID");
                        ui.add(egui::TextEdit::singleline(model).desired_width(f32::INFINITY));
                        ui.label("Reasoning effort");
                        ui.add(egui::TextEdit::singleline(effort).desired_width(f32::INFINITY));
                        multiline(ui, reason, "Why are you changing this connection setting?");
                        if ui.add_enabled(!model.trim().is_empty() && !effort.trim().is_empty() && !reason.trim().is_empty(),
                            theme::primary("Save reasoning settings")).clicked() {
                            command = Some(Command::Configure { persona: persona.clone(), model: Some(model.trim().into()),
                                effort: Some(effort.trim().into()), expected: Some(expected.clone()), reason: reason.clone() });
                        }
                    }
                    Dialog::Resume(form) => command = form.show(ui,self),
                    Dialog::ResumeAll(form) => command = form.show(ui,self),
                    Dialog::Agreement(form) => command = form.show(ui,self),
                    Dialog::Settings(form) => command = self.workspace_settings(ui, ctx, form),
                    Dialog::Render(form) => command=form.show(ui,self),
                });
                if self.submitting_dialog {
                    ui.label(if matches!(draft,Dialog::Render(_)) {"Running compiler…"} else {"Saving…"});
                }
                if let Some(error) = &self.error {
                    let color = ui.visuals().error_fg_color;
                    ui.add(egui::Label::new(egui::RichText::new(error.as_str()).color(color)).wrap());
                }
                });
            });
        if is_settings && (close_settings || ctx.input(|i| i.key_pressed(egui::Key::Escape))) {
            open = false;
        }
        if open {
            let request = if let Some(submission) = &command {
                if let Dialog::Agreement(form) = &mut draft {
                    match form.request_id() {
                        Ok(id) => Some(id),
                        Err(error) => { self.error=Some(error.to_string()); command=None; None }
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
                            Err(e) => { self.error = Some(e.to_string()); command = None; None }
                        }
                    } else { None }
                }
            } else { None };
            self.dialog = Some(draft);
            if let Some(command) = command {
                self.submitting_dialog = true;
                self.dispatch(ctx, command, request, start_workspace);
            }
        } else {
            self.dialog_scroll_identity = None;
            if matches!(draft, Dialog::Settings(_)) { self.save_layout(); }
        }
    }

    fn choose_person(&self, ui: &mut Ui, person: &mut String, include: impl Fn(&str) -> bool) -> bool {
        let choices: Vec<_> = self
            .records("personas")
            .iter()
            .map(|r| &r["body"])
            .filter(|p| include(s(p, "id")))
            .collect();
        let combo_width = ui.available_width().min(ui.spacing().combo_width);
        egui::ComboBox::from_id_salt("dialog-person")
            .width(combo_width)
            .selected_text(if person.is_empty() {
                if choices.is_empty() { "No eligible personas" } else { "Choose a persona…" }
            } else {
                self.label(person)
            })
            .show_ui(ui, |ui| {
                for p in &choices {
                    ui.selectable_value(person, s(p, "id").into(), s(p, "label"));
                }
            });
        let eligible = choices.iter().any(|p| p["id"] == *person);
        if !eligible && !person.is_empty() {
            let color = ui.visuals().warn_fg_color;
            ui.add(
                egui::Label::new(
                    egui::RichText::new("This persona is no longer eligible. The draft has not been redirected.")
                        .color(color),
                )
                .wrap(),
            );
        }
        eligible
    }

    fn workspace_settings(&mut self, ui: &mut Ui, ctx: &egui::Context, connection: &mut connection::Form) -> Option<Command> {
        ui.strong(format!("Writing as {}", self.operator));
        ui.small("This window keeps its operator name. To work here under another name, open a separate desk.");
        if ui.button("Open another desk…").clicked() { self.operator_desk.open(); }
        ui.separator();
        let command = connection.show(ui, self);
        ui.separator();
        ui.strong("Appearance");
        let dark = ui.horizontal_wrapped(|ui| {
            let graphite = ui.selectable_value(&mut self.layout.dark, true, "Graphite").changed();
            let paper = ui.selectable_value(&mut self.layout.dark, false, "Paper").changed();
            graphite || paper
        }).inner;
        let zoom = ui
            .add(
                egui::Slider::new(&mut self.layout.scale, theme::MIN_ZOOM..=theme::MAX_ZOOM)
                    .text(if ui.available_width() < 360.0_f32 { "Scale" } else { "Interface scale" })
                    .step_by(0.05_f64),
            )
            .changed();
        if dark || zoom {
            theme::apply(ctx, self.layout.dark, self.layout.scale);
            self.save_layout();
        }
        ui.separator();
        ui.strong("Panels");
        ui.checkbox(&mut self.layout.inspector, "Inspector");
        ui.checkbox(&mut self.layout.activity, "Activity dock");
        ui.horizontal_wrapped(|ui| {
            if ui.button("Reset layout").clicked() {
                self.layout = Layout::default();
                theme::apply(ctx, self.layout.dark, self.layout.scale);
                self.save_layout();
            }
            if ui.button("Save layout").clicked() {
                self.save_layout();
                self.notice = "Workspace layout saved".into();
            }
        });
        ui.separator();
        ui.strong("Workspace location");
        ui.add(egui::Label::new(self.root.display().to_string()).wrap());
        if ui.button("Copy location").clicked() {
            ctx.copy_text(self.root.display().to_string());
        }
        if ui.add_enabled(!self.busy, egui::Button::new("Back up workspace…")).clicked() {
            if let Some(archive) = rfd::FileDialog::new().set_title("Save workspace archive")
                .set_file_name("personas-workspace.sqlite").save_file() {
                self.command(ctx, Command::Backup { archive });
            }
        }
        command
    }
}
