//! Activity-scoped observations, retained events, and human participation.
pub(super) mod draft;
mod feed;
use feed::Hold;
mod tool_result;
mod journal;
mod work_status;
pub(super) use work_status::{peer_wakes, wake_event_name, wake_labels};

use super::*;
use ai_personas::neural::live::RunnerObservation;
use std::collections::VecDeque;

const PAGE: usize = 30;
const WIDE: f32 = 728.;

#[derive(Clone, Copy, Default, PartialEq)]
enum View {
    #[default]
    Live,
    Work,
    Journal,
    Status,
}

#[derive(Clone, Copy, Default, PartialEq)]
enum Pane {
    #[default]
    Timeline,
    People,
    Message,
}

enum WorkSection {
    Deliveries,
    BriefFiles,
}

#[derive(Clone, Copy, Default, PartialEq)]
enum Filter {
    #[default]
    Highlights,
    All,
    Messages,
    WithYou,
    Files,
    Tools,
    Problems,
}

impl Filter {
    const OPTIONS: [(Self, &'static str); 7] = [
        (Self::Highlights, "Highlights"),
        (Self::All, "All events"),
        (Self::Messages, "Messages"),
        (Self::WithYou, "With you"),
        (Self::Files, "Files & deliveries"),
        (Self::Tools, "Tools"),
        (Self::Problems, "Problems"),
    ];

    fn includes(self, event: &Value) -> bool {
        let kind = s(event, "kind");
        let tool = s(&event["body"], "tool");
        let is_tool = kind == "tool_result";
        let file = event["tool_outcome"]["file_reference"].is_string();
        let problem = is_problem_event(event);
        match self {
            Self::Highlights if is_tool => {
                file || problem
                    || matches!(
                        tool,
                        "asset.save"
                            | "asset.import"
                            | "asset.organize"
                            | "asset.register"
                            | "host.command"
                            | "host.start"
                            | "host.cancel"
                            | "command.run"
                            | "command.local"
                            | "workspace.open"
                            | "workspace.bundle"
                            | "web.fetch"
                            | "compute.run"
                            | "document.render_pdf"
                            | "geometry.render"
                    )
            }
            Self::Highlights => kind != "appraisal_selected",
            Self::All => true,
            Self::Messages => matches!(
                kind,
                "message"
                    | "reply"
                    | "user_message"
                    | "initialization_note"
                     | "human_request"
                     | "human_request_packet"
                    | "human_request_progress"
                    | "human_request_withdrawn"
                    | "asset_feedback"
                    | "request_message_sent"
                    | "request_review_sent"
                    | "requester_message"
                    | "requester_review"
                    | "request_reply"
            ),
            Self::WithYou => {
                recipient(event) == "user"
                    || matches!(
                        kind,
                        "user_message"
                            | "human_request_progress"
                            | "user_acceptance"
                            | "requirements_amended"
                            | "explicit_resume"
                    )
                    || event["body"]["author_kind"] == "operator"
                    || event["body"]["recipient_kind"] == "operator"
            }
            Self::Files => {
                file || event["tool_outcome"]["retrieved_object"].is_string() || event["tool_outcome"]["captured_zip"].is_string()
                    || captured_files(event).is_some()
                    || human_file_count(event) > 0 || feedback_reference(event).is_some()
                    || matches!(
                        kind,
                         "delivery" | "request_delivery" | "human_request_packet" | "package_review" | "user_acceptance" | "asset_feedback"
                    )
                    || (is_tool && matches!(
                        tool,
                        "asset.save" | "asset.register" | "asset.retire" | "geometry.render" | "document.render_pdf"
                    ))
            }
            Self::Tools => is_tool,
            Self::Problems => problem,
        }
    }
}

pub(super) struct Board {
    view: View,
    scope: String,
    pane: Pane,
    message_requested: bool,
    filter: Filter,
    person: String,
    search: String,
    person_labels: BTreeMap<String, String>,
    indexed: usize,
    matches: Vec<usize>,
    hold: Option<Hold>,
    limit: usize,
    jump_to_latest: bool,
    work_focus: Option<WorkSection>,
    journal: journal::Journal,
    expanded: Option<i64>,
    draft_call: String,
    traces: BTreeMap<String, VecDeque<(i64, u64)>>,
}

impl Default for Board {
    fn default() -> Self {
        Self {
            view: View::Live,
            scope: String::new(),
            pane: Pane::Timeline,
            message_requested: false,
            filter: Filter::Highlights,
            person: String::new(),
            search: String::new(),
            person_labels: BTreeMap::new(),
            indexed: 0,
            matches: Vec::new(),
            hold: None,
            limit: PAGE,
            jump_to_latest: true,
            work_focus: None,
            journal: Default::default(),
            expanded: None,
            draft_call: String::new(),
            traces: BTreeMap::new(),
        }
    }
}

impl Board {
    pub(super) fn show_activity(&mut self, work: &str) {
        self.select_scope(work);
        self.view = View::Live;
    }

    pub(super) fn show_message(&mut self, work: &str) {
        self.select_scope(work);
        self.message_requested = true;
    }

    pub(super) fn show_person_timeline(&mut self, work: &str, person: &str) {
        self.show_activity(work);
        self.message_requested = false;
        self.pane = Pane::Timeline;
        self.filter = Filter::All;
        self.person = person.to_owned();
        self.search.clear();
        self.hold = None;
        self.reset_filter();
    }

    pub(super) fn show_event(&mut self, work: &str, sequence: i64, observed: i64) {
        self.show_activity(work);
        self.message_requested = false;
        self.pane = Pane::Timeline;
        self.filter = Filter::All;
        self.person.clear();
        self.search.clear();
        self.reset_filter();
        self.hold = Some(Hold::new(sequence, observed));
        self.expanded = Some(sequence);
    }

    pub(super) fn take_delivery_focus(&mut self) -> bool {
        self.work_focus
            .take_if(|focus| matches!(focus, WorkSection::Deliveries))
            .is_some()
    }

    pub(super) fn take_files_focus(&mut self) -> bool {
        self.work_focus
            .take_if(|focus| matches!(focus, WorkSection::BriefFiles))
            .is_some()
    }

    fn select_scope(&mut self, work: &str) {
        if self.scope != work {
            *self = Self {
                view: self.view,
                scope: work.into(),
                ..Self::default()
            };
        }
    }

    fn reset_filter(&mut self) {
        self.indexed = 0;
        self.matches.clear();
        self.expanded = None;
        self.limit = PAGE;
        self.jump_to_latest = true;
    }

    fn index(&mut self, events: &[Value]) {
        if self.indexed > events.len() {
            self.reset_filter();
        }
        let needle = self.search.trim().to_lowercase();
        for (offset, event) in events[self.indexed..].iter().enumerate() {
            if event["work"] != self.scope
                || !self.filter.includes(event)
                || !(self.person.is_empty()
                    || event["actor"] == self.person
                    || recipient(event) == self.person)
                || (!needle.is_empty() && !event_matches_search(event, &needle, &self.person_labels))
            {
                continue;
            }
            let index = self.indexed + offset;
            // Current deliveries have a public notice and an addressed package
            // in one transaction. Older activities may contain just the notice.
            if self.filter == Filter::Highlights
                && event["kind"] == "delivery"
                && event["target"] == "*"
                && event["body"]["reference"].is_string()
                && events.get(index + 1).is_some_and(|next| {
                    next["kind"] == "delivery"
                        && next["work"] == self.scope
                        && next["target"] != "*"
                        && next["body"]["reference"] == event["body"]["reference"]
                })
            {
                continue;
            }
            self.matches.push(index);
        }
        self.indexed = events.len();
    }

    fn observe(&mut self, calls: &[Value], runner: &RunnerObservation) {
        let observed = |call: &Value| {
            call["work"] == self.scope && runner.has_worker(s(call, "work"), s(call, "actor"))
        };
        self.traces.retain(|id, _| {
            calls.iter().any(|c| c["id"] == *id && observed(c))
        });
        for call in calls.iter().filter(|c| observed(c)) {
            let (Some(at), Some(bytes)) =
                (call["observed_at"].as_i64(), call["stream_bytes"].as_u64())
            else {
                continue;
            };
            let samples = self.traces.entry(s(call, "id").into()).or_default();
            match samples.back_mut() {
                Some((time, count)) if *time == at => *count = (*count).max(bytes),
                Some((time, count)) if at < *time || bytes <= *count => {}
                _ => {
                    samples.push_back((at, bytes));
                    if samples.len() > 32 {
                        samples.pop_front();
                    }
                }
            }
        }
    }
}

fn is_problem_event(event: &Value) -> bool {
    event["tool_outcome"]["problem"] == true
        || matches!(
            s(event, "kind"),
            "provider_failure"
                | "decision_rejected"
                | "character_input_unverified"
                | "uncertain_effect"
                | "uncertain_job"
                | "runner_failure"
                | "recovered_invocation"
        )
}

fn timeline_accent(event: &Value, p: theme::Palette) -> Option<Color32> {
    if is_problem_event(event) {
        return Some(p.ink(Color32::from_rgb(237, 133, 130)));
    }
    match s(event, "kind") {
        "delivery" | "request_delivery" => Some(p.ink(PURPLE)),
        "package_review" => Some(match s(&event["body"], "verdict") {
            "concern" => p.ink(theme::ACCENT),
            "supported" => p.ink(TEAL),
            _ => p.ink(PURPLE),
        }),
        "user_acceptance" => Some(if event["body"]["decision"]["accepted"] == true {
            p.ink(theme::GREEN)
        } else {
            p.ink(theme::ACCENT)
        }),
        _ => None,
    }
}

fn event_matches_search(
    event: &Value,
    needle: &str,
    labels: &BTreeMap<String, String>,
) -> bool {
    let contains = |hay: &str| !hay.is_empty() && hay.to_lowercase().contains(needle);
    let actor = s(event, "actor");
    let target = recipient(event);
    if contains(actor)
        || contains(target)
        || labels.get(actor).is_some_and(|l| l.contains(needle))
        || labels.get(target).is_some_and(|l| l.contains(needle))
        || contains(s(event, "kind"))
        || contains(event_text(event))
    {
        return true;
    }
    let body = &event["body"];
    let outcome = &event["tool_outcome"];
    if contains(s(body, "tool"))
        || contains(s(body, "title"))
        || contains(s(body, "delivery_title"))
        || contains(s(outcome, "label"))
        || contains(s(outcome, "file_path"))
        || contains(s(outcome, "file_reference"))
        || contains(s(outcome, "final_url"))
    {
        return true;
    }
    if let Some(seq) = event["event"].as_i64() {
        if format!("#{seq}").contains(needle) {
            return true;
        }
    }
    if let Some(outputs) = outcome["outputs"].as_object() {
        if outputs.keys().any(|name| name.to_lowercase().contains(needle)) {
            return true;
        }
    }
    if let Some(attachments) = body["attachments"].as_array() {
        if attachments
            .iter()
            .filter_map(|f| f["name"].as_str())
            .any(|name| name.to_lowercase().contains(needle))
        {
            return true;
        }
    }
    false
}

fn recipient(event: &Value) -> &str {
    if matches!(
        s(event, "kind"),
        "request_message_sent" | "request_review_sent"
    ) {
        s(&event["body"], "to")
    } else {
        s(event, "target")
    }
}

fn captured_files(event: &Value) -> Option<(&str, &serde_json::Map<String, Value>)> {
    if event["kind"] != "tool_result"
        || !matches!(event["body"]["tool"].as_str(), Some("command.local" | "command.run"))
    {
        return None;
    }
    let result = &event["tool_outcome"];
    let receipt = result["receipt"].as_str()?.strip_prefix("command_run:")?;
    let (_, revision) = receipt.rsplit_once('@')?;
    revision.parse::<u64>().ok().filter(|n| *n > 0)?;
    let outputs = result["outputs"].as_object()?;
    if outputs.is_empty() {
        return None;
    }
    Some((result["receipt"].as_str()?, outputs))
}

fn human_file_count(event: &Value) -> usize {
    if event["invocation"].is_null()
        && matches!(s(event, "kind"), "user_message" | "requirements_amended")
    {
        event["body"]["attachments"].as_array().map_or(0, Vec::len)
    } else {
        0
    }
}

fn feedback_reference(event: &Value) -> Option<&str> {
    if event["kind"] == "user_message" && event["invocation"].is_null() {
        event["body"]["delivery"]
            .as_str()
            .filter(|r| r.starts_with("delivery:"))
    } else {
        None
    }
}

pub(super) fn age(seconds: i64) -> String {
    let seconds = seconds.max(0);
    match seconds {
        0..60 => format!("{seconds}s"),
        60..3600 => format!("{}m {}s", seconds / 60, seconds % 60),
        3600..86400 => format!("{}h {}m", seconds / 3600, (seconds % 3600) / 60),
        _ => format!("{}d {}h", seconds / 86400, (seconds % 86400) / 3600),
    }
}

pub(super) fn foreground_details(ui: &mut Ui, effect: &Value, now: i64) -> Option<String> {
    let request = &effect["foreground"];
    let decision = request["decision"].as_str()?;
    let accepted = request["accepted_at"].as_i64()?;
    let program = request["program"].as_str()?;
    let directory = match request["directory"].as_str() {
        Some("workspace") => "Shared project",
        Some("scratch") => "Scratch directory",
        _ => "Local command",
    };
    ui.add(egui::Label::new(RichText::new(format!("{directory} · {program}")).small()).truncate())
        .on_hover_text(program);
    let deadline = match request["timeout_seconds"].as_u64() {
        Some(s) => format!("Process deadline: {s} s from launch"),
        None if request["timeout_seconds"].is_null() => "No process deadline selected".into(),
        _ => "Process deadline unavailable".into(),
    };
    ui.weak(RichText::new(deadline).small());
    ui.link(RichText::new(format!("Decision accepted {} ago", age(now.saturating_sub(accepted)))).small())
        .on_hover_text(format!("Open the persona's decision at {}. The process may have started later.", time_label(accepted)))
        .clicked().then(|| decision.to_owned())
}

pub(super) fn prepared_selection(ui: &mut Ui, call: &Value) {
    let selection = &call["prepared_selection"];
    let (Some(model), Some(effort)) = (selection["model"].as_str(), selection["effort"].as_str()) else { return };
    let route = selection["transport_profile"].as_str().and_then(crate::desktop::providers::transport_label);
    let line = format!("{model} · {effort} · {}", route.unwrap_or("Configured provider"));
    ui.add(egui::Label::new(RichText::new(&line).small()).truncate())
        .on_hover_text(format!("{line}\nSelected at preparation from {}. This is not a provider report.", s(selection, "source")));
}

fn has_recent_bytes(call: &Value, now: i64) -> bool {
    call["stream_bytes"].as_u64().is_some_and(|b| b > 0)
        && call["observed_at"]
            .as_i64()
            .is_some_and(|t| (0..=3).contains(&now.saturating_sub(t)))
}

pub(super) fn call_stage(call: &Value, now: i64, worker: bool) -> &'static str {
    let initializing = call["stage"] == "initialization";
    let recovering = call["stage"] == "context_recovery";
    if call["state"] == "uncertain" {
        return match s(call, "stage") {
            "initialization" => "Initialization outcome unresolved",
            "assessment" => "Assessment outcome unresolved",
            "context_recovery" => "Context recovery outcome unresolved",
            "ordinary" => "Decision outcome unresolved",
            _ => "Call outcome unresolved",
        };
    }
    if !worker {
        return match s(call, "state") {
            "probe_prepared" => "Recorded assessment preparation",
            "prepared" if initializing => "Recorded initialization preparation",
            "prepared" if recovering => "Recorded context recovery preparation",
            "prepared" => "Recorded decision preparation",
            "probe_dispatched" => "Recorded assessment dispatch",
            "dispatched" if initializing => "Recorded initialization dispatch",
            "dispatched" if recovering => "Recorded context recovery dispatch",
            "dispatched" => "Recorded decision dispatch",
            "responded" if initializing => "Recorded initialization response",
            "responded" if recovering => "Recorded context recovery response",
            "responded" => "Recorded response",
            _ => "Recorded model call",
        };
    }
    match s(call, "state") {
        "prepared" if initializing => "Initialization prepared",
        "prepared" if recovering => "Context recovery prepared",
        "prepared" => "Decision prepared",
        "probe_prepared" => "Assessment prepared",
        "responded" if initializing => "Initialization response received",
        "responded" if recovering => "Context recovery response received",
        "responded" => "Response received",
        "probe_dispatched" if has_recent_bytes(call, now) => "Receiving assessment",
        "dispatched" if initializing && has_recent_bytes(call, now) => "Receiving initialization",
        "dispatched" if recovering && has_recent_bytes(call, now) => "Receiving context recovery",
        "dispatched" if has_recent_bytes(call, now) => "Receiving response",
        "probe_dispatched" => "Assessment dispatched",
        "dispatched" if initializing => "Initialization dispatched",
        "dispatched" if recovering => "Context recovery dispatched",
        "dispatched" => "Decision dispatched",
        _ => "Model call",
    }
}

pub(super) fn effect_stage(effect: &Value, worker: bool) -> &'static str {
    match (s(effect, "state"), effect["job"].is_string(), worker) {
        ("uncertain", true, _) => "Job outcome unresolved",
        ("uncertain", false, _) => "Tool outcome unresolved",
        ("dispatched", true, true) => "Background job running",
        ("dispatched", false, true) => "Tool dispatched",
        ("dispatched", true, false) => "Recorded running job",
        ("dispatched", false, false) => "Recorded tool dispatch",
        ("pending", true, _) => "Background job queued",
        ("pending", false, _) => "Tool queued",
        _ => "Tool status",
    }
}

fn dot(ui: &mut Ui, color: Color32) {
    let (r, _) = ui.allocate_exact_size(egui::vec2(10., 12.), egui::Sense::hover());
    ui.painter().circle_filled(r.center(), 3.3, color);
}

fn small_text(ui: &mut Ui, text: impl Into<String>) {
    ui.label(
        RichText::new(text)
            .size(12.)
            .color(theme::palette(ui).muted),
    );
}

impl App {
    pub(super) fn show_activity_view(&mut self, ui: &mut Ui) -> bool {
        self.live_board.select_scope(&self.work);
        let available = ui.available_width();
        ui.horizontal_wrapped(|ui| {
            ui.selectable_value(&mut self.live_board.view, View::Live, "Live activity");
            ui.selectable_value(&mut self.live_board.view, View::Work, "Work & deliveries");
            ui.selectable_value(&mut self.live_board.view, View::Journal, "Decision journal")
                .on_hover_text("Follow each persona’s assessment, remaining work and chosen next step.");
            if !self.work.is_empty() {
                let open = self.home_index.activity(&self.work).is_some_and(|a| a.phase == "open");
                let n = self.records("participation").iter().filter(|r| open && r["body"]["work"] == self.work
                    && work_status::current_wait(&r["body"])).count();
                let label = if n > 0 && available >= 670. {
                    format!("Work status · {}", counted(n as u64, "wait choice", "wait choices"))
                } else { "Work status".into() };
                ui.selectable_value(&mut self.live_board.view, View::Status, label)
                    .on_hover_text("See chosen waits, actual wake conditions and unfinished outcomes for this activity.");
            }
            let mut earlier = |ui: &mut Ui| {
                if ui
                    .add_enabled(!self.work.is_empty(), egui::Button::new("Earlier work…"))
                    .on_hover_text("Inspect files and deliveries from earlier activities")
                    .clicked()
                {
                    let work = self.work.clone();
                    self.open_sources(ui.ctx(), &work, None);
                }
            };
            if available >= 700. {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), earlier);
            } else {
                earlier(ui);
            }
        });
        ui.add_space(7.);
        match self.live_board.view {
            View::Work => false,
            View::Live => { self.studio_live(ui); true }
            View::Journal => { self.decision_journal(ui); true }
            View::Status => { self.activity_work_status(ui); true }
        }
    }

    pub(super) fn studio_live(&mut self, ui: &mut Ui) {
        if self.work.is_empty() {
            if self.snapshot.status.is_null() {
                ui.weak("Loading activities…");
            } else {
                self.activity_overview(ui);
            }
            return;
        }
        let now = ai_personas::neural::now();
        self.live_board.observe(&self.snapshot.active, &self.runner_observation);
        self.live_heading(ui, now);
        let people = self.live_people();

        // A pinned, wrapping composer can consume the entire timeline on a
        // short desk. Give the same addressed drafts their own pane there.
        let short = ui.available_height() < 270.;
        let wide = !short && ui.available_width() >= WIDE;
        if std::mem::take(&mut self.live_board.message_requested) && short {
            self.live_board.pane = Pane::Message;
        }
        if !short {
            if self.live_board.pane == Pane::Message {
                self.live_board.pane = Pane::Timeline;
            }
            egui::TopBottomPanel::bottom("live-message-composer")
                .frame(egui::Frame::new().inner_margin(egui::Margin {
                    top: 8,
                    ..Default::default()
                }))
                .default_height(103.)
                .resizable(false)
                .show_separator_line(false)
                .show_inside(ui, |ui| self.live_composer(ui));
        }
        // Clip the reading panes even when a reply grows between frames.
        ui.set_clip_rect(ui.clip_rect().intersect(ui.available_rect_before_wrap()));
        if wide {
            let width = (ui.available_width() * 0.30).clamp(231., 326.);
            egui::SidePanel::right("live-people-panel")
                .exact_width(width)
                .resizable(false)
                .show_separator_line(false)
                .frame(egui::Frame::new().inner_margin(egui::Margin {
                    left: 12,
                    ..Default::default()
                }))
                .show_inside(ui, |ui| self.live_roster(ui, &people, now));
        } else {
            ui.horizontal_wrapped(|ui| {
                ui.selectable_value(&mut self.live_board.pane, Pane::Timeline, "Timeline");
                ui.selectable_value(
                    &mut self.live_board.pane,
                    Pane::People,
                    format!("People & tools  {}", people.len()),
                );
                if short {
                    let label = self
                        .live_composer
                        .selected_status(&self.work)
                        .map_or_else(|| "Message".into(), |s| format!("Message · {s}"));
                    ui.selectable_value(&mut self.live_board.pane, Pane::Message, label);
                }
            });
            ui.add_space(3.);
        }
        if short && self.live_board.pane == Pane::Message {
            egui::ScrollArea::vertical()
                .id_salt(("live-message-pane", &self.work))
                .show(ui, |ui| self.live_composer(ui));
        } else if wide || self.live_board.pane == Pane::Timeline {
            self.live_timeline(ui, &people, wide);
        } else {
            self.live_roster(ui, &people, now);
        }
    }

    fn live_heading(&mut self, ui: &mut Ui, now: i64) {
        let p = theme::palette(ui);
        let ended = self
            .records("work")
            .iter()
            .any(|r| r["body"]["id"] == self.work && r["body"]["phase"] == "dissolved");
        let following = self
            .following
            .as_ref()
            .is_some_and(|(work, _)| work.as_deref().is_none_or(|w| w == self.work));
        let whole_workspace = self.following.as_ref().is_some_and(|(work, _)| work.is_none());
        let runner_seen = matches!(&self.runner_observation, RunnerObservation::Observed { .. });
        let worker = |record: &Value| self.runner_observation.has_worker(s(record, "work"), s(record, "actor"));
        let (calls, retained): (Vec<_>, Vec<_>) = self
            .snapshot
            .active
            .iter()
            .filter(|c| c["work"] == self.work)
            .partition(|c| worker(c));
        let effects: Vec<_> = self
            .snapshot
            .active_effects
            .iter()
            .filter(|e| e["work"] == self.work)
            .collect();
        let working: Vec<_> = effects
            .iter()
            .filter(|e| e["state"] == "dispatched" && worker(e))
            .collect();
        let recorded_tools = effects.iter().filter(|e| e["state"] == "dispatched" && !worker(e)).count();
        let queued = effects.iter().filter(|e| e["state"] == "pending").count();
        let uncertain = effects.iter().any(|e| e["state"] == "uncertain")
            || self.snapshot.uncertain_calls.iter().any(|c| c["work"] == self.work);
        let blocked = self.records("controls").iter().find(|control| {
            let scope = s(control, "scope");
            control["state"] != "running"
                && (matches!(scope, "admission" | "global") || scope.strip_prefix("work:") == Some(self.work.as_str()))
        }).map(|c| (s(c,"state").to_owned(),s(c,"reason").to_owned()));
        let stream = calls
            .iter()
            .filter(|c| has_recent_bytes(c, now))
            .max_by_key(|c| c["observed_at"].as_i64());
        let (state, color) = if let Some(call) = stream {
            (
                format!(
                    "{} · {} received",
                    self.label(s(call, "actor")),
                    size(call["stream_bytes"].as_u64().unwrap_or(0))
                ),
                p.ink(TEAL),
            )
        } else if !calls.is_empty() {
            let call = calls[0];
            (
                if calls.len() == 1 {
                    format!(
                        "{} · {}",
                        self.label(s(call, "actor")),
                        call_stage(call, now, true)
                    )
                } else {
                    format!("{} model calls", calls.len())
                },
                p.ink(TEAL),
            )
        } else if let Some(effect) = working.first() {
            (
                if working.len() == 1 { effect_stage(effect, true).to_owned() }
                else { format!("{} tools dispatched", working.len()) },
                p.ink(TEAL),
            )
        } else if uncertain {
            ("Unresolved outcome".into(), p.ink(theme::ACCENT))
        } else if !retained.is_empty() {
            (if retained.len() == 1 { call_stage(retained[0], now, false).into() }
                else { format!("{} recorded model calls", retained.len()) }, p.muted)
        } else if recorded_tools > 0 {
            (counted(recorded_tools as u64, "recorded tool dispatch", "recorded tool dispatches"), p.muted)
        } else if queued > 0 {
            (
                format!(
                    "{queued} {} queued",
                    if queued == 1 { "tool" } else { "tools" }
                ),
                p.muted,
            )
        } else if ended {
            ("Activity ended".into(), p.muted)
        } else if let Some((control, _)) = &blocked {
            (format!("Scheduling {control}"), p.ink(theme::ACCENT))
        } else if runner_seen {
            // A different Studio window may own the listener. Report its scope,
            // not whether this particular window started it.
            (self.runner_status_text(), p.ink(TEAL))
        } else {
            ("No calls in progress".into(), p.muted)
        };
        // The workspace context bar already names this activity on short windows.
        if ui.available_height() >= 410. {
            ui.add(egui::Label::new(RichText::new(self.task_title()).size(23.).strong()).truncate())
                .on_hover_text(self.task_title());
        }
        ui.horizontal_wrapped(|ui| {
            dot(ui, color);
            let status = ui.label(RichText::new(state).size(13.).color(color));
            if let Some((_, reason)) = &blocked { status.on_hover_text(reason); }
            ui.separator();
            self.live_shortcuts(ui);
            if self.resume_all_button(ui) { self.review_resume_all(); }
            if following {
                if ui
                    .small_button(if whole_workspace { "Finish workspace run" } else { "Finish run" })
                    .on_hover_text("Finish admitted work and release the current listener")
                    .clicked()
                {
                    self.finish_following();
                }
            } else if !ended && blocked.is_none() && !self.running && !runner_seen {
                if ui
                    .add_enabled(self.can_start_run(), egui::Button::new("Run activity").small())
                    .clicked()
                {
                    self.follow_activity(ui.ctx());
                }
            }
        });
        ui.add_space(7.);
    }

    fn live_shortcuts(&mut self, ui: &mut Ui) {
        let requests: Vec<_> = self
            .records("human_requests")
            .iter()
            .filter(|r| {
                r["body"]["work"] == self.work
                    && matches!(s(&r["body"], "state"), "open" | "in_progress")
            })
            .collect();
        let mut open = None;
        let mut inbox = false;
        let tint = if requests.is_empty() {
            theme::palette(ui).muted
        } else {
            theme::palette(ui).ink(theme::ACCENT)
        };
        ui.menu_button(
            RichText::new(format!("Needs you  {}", requests.len()))
                .size(13.)
                .color(tint),
            |ui| {
                if requests.is_empty() {
                    ui.weak("No active outside steps in this activity.");
                }
                for request in &requests {
                    let body = &request["body"];
                    if ui
                        .button(format!(
                            "{} · {}",
                            self.label(s(body, "requester")),
                            excerpt(s(body, "title"), 54)
                        ))
                        .on_hover_text(s(body, "action"))
                        .clicked()
                    {
                        open = Some(s(&request["reference"], "id").to_owned());
                        ui.close();
                    }
                }
                ui.separator();
                if ui.button("Open workspace inbox").clicked() {
                    inbox = true;
                    ui.close();
                }
            },
        );
        if let Some(id) = open {
            self.show_human_request(&id);
        } else if inbox {
            self.inbox.list();
            self.layout.editor = Editor::Inbox;
        }
        let n = self
            .records("deliveries")
            .iter()
            .filter(|r| r["body"]["work"] == self.work)
            .count();
        if ui
            .small_button(format!("Packages  {n}"))
            .on_hover_text("Go to this activity’s delivered work")
            .clicked()
        {
            self.live_board.view = View::Work;
            self.live_board.work_focus = Some(WorkSection::Deliveries);
        }
        let files = self
            .records("work")
            .iter()
            .map(|record| &record["body"])
            .find(|work| work["id"] == self.work)
            .map_or(0, |work| {
                let original = work["materials"].as_array().map_or(0, Vec::len);
                let added: usize = work["amendments"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|amendment| amendment["attachments"].as_array())
                    .map(Vec::len)
                    .sum();
                original + added
            });
        if files > 0
            && ui.small_button(format!("Brief files · {files}"))
                .on_hover_text("Open the files supplied with this brief and its amendments")
                .clicked()
        {
            self.live_board.view = View::Work;
            self.live_board.work_focus = Some(WorkSection::BriefFiles);
        }
    }

    fn live_people(&self) -> Vec<String> {
        let mut people: BTreeSet<_> = self
            .records("participation")
            .iter()
            .filter(|r| r["body"]["work"] == self.work)
            .map(|r| s(&r["body"], "persona").to_owned())
            .collect();
        for item in self
            .snapshot
            .active
            .iter()
            .chain(&self.snapshot.active_effects)
            .chain(&self.snapshot.uncertain_calls)
            .filter(|a| a["work"] == self.work)
        {
            people.insert(s(item, "actor").into());
        }
        let mut people: Vec<_> = people.into_iter().collect();
        people.sort_by_cached_key(|id| {
            let active = self.runner_observation.has_worker(&self.work, id);
            (!active, self.label(id).to_lowercase())
        });
        people
    }

    fn live_roster(&mut self, ui: &mut Ui, people: &[String], now: i64) {
        let p = theme::palette(ui);
        egui::Frame::new()
            .fill(p.panel)
            .stroke(Stroke::new(1.0_f32, p.border))
            .corner_radius(7)
            .inner_margin(10)
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal(|ui| {
                    theme::glyph(ui, Icon::People, p.muted);
                    ui.label(RichText::new("People & tools").size(16.).strong());
                    small_text(ui, people.len().to_string());
                });
                ui.add_space(4.);
                egui::ScrollArea::vertical()
                    .id_salt(("live-roster", &self.work))
                    .min_scrolled_height(0.)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        if people.is_empty() {
                            ui.weak("No participants in this activity.");
                        }
                        for person in people {
                            ui.push_id(person, |ui| {
                                let working =
                                    self.runner_observation.has_worker(&self.work, person);
                                let stripe = if working {
                                    p.ink(TEAL)
                                } else {
                                    p.ink(self.color(person))
                                };
                                let inner = egui::Frame::new()
                                    .fill(p.field)
                                    .stroke(Stroke::new(1.0_f32, p.border))
                                    .corner_radius(6)
                                    .inner_margin(egui::Margin {
                                        left: 11,
                                        right: 8,
                                        top: 8,
                                        bottom: 8,
                                    })
                                    .show(ui, |ui| {
                                        ui.set_min_width(ui.available_width());
                                        self.live_person(ui, person, now);
                                    });
                                let rect = inner.response.rect.shrink(1.0_f32);
                                ui.painter().line_segment(
                                    [
                                        rect.left_top() + egui::vec2(1.25_f32, 6.0_f32),
                                        rect.left_bottom() + egui::vec2(1.25_f32, -6.0_f32),
                                    ],
                                    Stroke::new(2.5_f32, stripe),
                                );
                                ui.add_space(6.);
                            });
                        }
                    });
            });
    }

    fn live_person(&mut self, ui: &mut Ui, person: &str, now: i64) {
        let p = theme::palette(ui);
        let name = self.label(person).to_owned();
        let color = p.ink(self.color(person));
        let can_message = self
            .records("participation")
            .iter()
            .any(|r| r["body"]["work"] == self.work && r["body"]["persona"] == person);
        ui.horizontal(|ui| {
            if avatar(ui, &name, color, 26.)
                .on_hover_text("Open persona")
                .clicked()
            {
                self.show_person(person);
            }
            let width = (ui.available_width() - 34.).max(35.);
            ui.allocate_ui_with_layout(
                egui::vec2(width, 24.),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    ui.set_min_width(width);
                    if ui
                        .add(
                            egui::Label::new(RichText::new(&name).strong())
                                .truncate()
                                .sense(egui::Sense::click()),
                        )
                        .on_hover_text(format!("{name} · open persona"))
                        .clicked()
                    {
                        self.show_person(person);
                    }
                },
            );
            if can_message
                && theme::icon_button(ui, Icon::Conversation, &format!("Message {name}")).clicked()
            {
                self.address_in_live(person);
            }
        });
        // Compact timeline filter toggle + live Mind Strip (Epoch + Appraisal Basis + top 3 live character drives)
        let filtered = self.live_board.person == person;
        let epoch = self
            .records("personas")
            .iter()
            .find(|r| s(&r["body"], "id") == person)
            .and_then(|r| r["body"]["epoch"].as_u64())
            .unwrap_or(0);
        let (live_eval, base_eval, basis_code, basis_label) =
            ecosystem::persona_live_eval(self, person, Some(&self.work));
        let mut toggle_filter = false;
        let mut open_lab = false;
        ui.add_space(3.);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 4.;
            let filter_btn = egui::Button::new(
                RichText::new(if filtered { "Filtered" } else { "Filter" })
                    .size(11.)
                    .color(if filtered { color } else { p.text }),
            )
            .small()
            .selected(filtered);
            if ui
                .add(filter_btn)
                .on_hover_text(if filtered {
                    format!("Showing {name} in timeline · click to show everyone")
                } else {
                    format!("Focus timeline on {name}")
                })
                .clicked()
            {
                toggle_filter = true;
            }
            if epoch > 0 || live_eval.is_some() {
                theme::badge(ui, &format!("E{epoch}"), color);
                theme::badge(
                    ui,
                    if basis_code == "contextual" { "Contextual" } else { basis_label },
                    if basis_code == "contextual" { TEAL } else { p.muted },
                );
                if ui
                    .link(RichText::new("Mind →").size(11.))
                    .on_hover_text("Inspect live character network in Character Lab")
                    .clicked()
                {
                    open_lab = true;
                }
            }
        });
        if let Some(ev) = live_eval {
            let drives = ecosystem::top_drives(ev, 3)
                .into_iter()
                .map(|(k, v)| {
                    let delta = if basis_code == "contextual" {
                        base_eval
                            .and_then(|b| b.outputs.get(&k))
                            .map(|b| v - b.value)
                            .filter(|d| d.abs() >= 0.08)
                    } else {
                        None
                    };
                    match delta {
                        Some(d) => format!("{} {:+.2} ({:+.2})", title(&k), v, d),
                        None => format!("{} {:+.2}", title(&k), v),
                    }
                })
                .collect::<Vec<_>>()
                .join(" · ");
            ui.label(RichText::new(drives).monospace().size(10.5).color(p.muted));
        }
        if toggle_filter {
            if filtered {
                self.live_board.person.clear();
            } else {
                self.live_board.person = person.to_owned();
                self.live_board.pane = Pane::Timeline;
            }
            self.live_board.reset_filter();
        }
        if open_lab {
            self.persona = person.to_owned();
            self.layout.editor = Editor::Character;
        }
        let calls = self
            .snapshot
            .active
            .iter()
            .filter(|c| c["work"] == self.work && c["actor"] == person);
        let effects = self
            .snapshot
            .active_effects
            .iter()
            .filter(|e| e["work"] == self.work && e["actor"] == person);
        let mut occupied = false;
        let mut open = None;
        let worker = self.runner_observation.has_worker(&self.work, person);
        for call in calls {
            occupied = true;
            let color = if worker { p.ink(TEAL) } else { p.muted };
            ui.horizontal_wrapped(|ui| {
                dot(ui, color);
                ui.label(
                    RichText::new(call_stage(call, now, worker))
                        .size(13.)
                        .strong()
                        .color(color),
                );
                if let Some(at) = call["created"].as_i64() {
                    ui.label(
                        RichText::new(age(now.saturating_sub(at)))
                            .size(12.)
                            .color(p.muted),
                    )
                    .on_hover_text(format!("Prepared at {}", time_label(at)));
                }
            });
            prepared_selection(ui, call);
            if let (Some(bytes), Some(at)) =
                (call["stream_bytes"].as_u64(), call["observed_at"].as_i64())
            {
                let elapsed = now.saturating_sub(at);
                let when = if elapsed <= 0 {
                    "just now".into()
                } else {
                    format!("{} ago", age(elapsed))
                };
                small_text(ui, format!("{} B received · last observed {when}", number(bytes)));
                if worker {
                    if let Some(samples) = self.live_board.traces.get(s(call, "id")) {
                        draw_trace(ui, samples, p.ink(TEAL));
                    }
                }
            } else if matches!(s(call, "state"), "dispatched" | "probe_dispatched") {
                small_text(ui, "No response bytes observed");
            }
        }
        for call in self.snapshot.uncertain_calls.iter()
            .filter(|c| c["work"] == self.work && c["actor"] == person) {
            occupied = true;
            ui.label(RichText::new(call_stage(call, now, false)).small().color(p.ink(theme::ACCENT)))
                .on_hover_text(s(call, "id"));
        }
        for effect in effects {
            occupied = true;
            let state = effect_stage(effect, worker);
            let color = match s(effect, "state") {
                "dispatched" if worker => p.ink(TEAL),
                "uncertain" => p.ink(theme::ACCENT),
                _ => p.muted,
            };
            ui.horizontal_wrapped(|ui| {
                dot(ui, color);
                ui.label(RichText::new(state).size(13.).strong().color(color));
            });
            let reference = effect["job"].as_str().or(effect["operation"].as_str());
            if let Some(reference) = reference {
                if ui
                    .link(RichText::new(s(effect, "tool")).size(13.))
                    .on_hover_text("Inspect the retained job or tool request")
                    .clicked()
                {
                    open = Some(reference.to_owned());
                }
            } else {
                small_text(ui, s(effect, "tool"));
            }
            if let Some(reference) = foreground_details(ui, effect, now) {
                open = Some(reference);
            }
            if let Some(start) = effect["started"].as_i64() {
                small_text(
                    ui,
                    format!("Started {} ago", age(now.saturating_sub(start))),
                );
            }
            if !effect["cancellation"].is_null() {
                small_text(ui, "Cancellation requested");
            }
        }
        if worker && !occupied {
            occupied = true;
            theme::badge(ui, "Admitted by runner", TEAL);
        }
        if let Some(reference) = open {
            self.open_resource(ui.ctx(), reference);
        }
        if !occupied {
            let part = self
                .records("participation")
                .iter()
                .map(|r| &r["body"])
                .find(|b| b["work"] == self.work && b["persona"] == person)
                .unwrap_or(&Value::Null);
            let state = self.persona_state(person);
            ui.label(RichText::new(state).size(13.).strong().color(p.muted));
            let continuation = &part["continuation"];
            let reason = continuation["reason"]
                .as_str()
                .or(continuation["purpose"].as_str())
                .unwrap_or("");
            let still_here = part["accepted"] == true
                && part["departure"].is_null()
                && part["closed_by_activity"].is_null();
            let open = still_here
                && !self
                    .records("work")
                    .iter()
                    .any(|r| r["body"]["id"] == self.work && r["body"]["phase"] == "dissolved");
            if open && !reason.is_empty() {
                let preview = preview_text(reason, 100);
                ui.add(egui::Label::new(RichText::new(preview).size(12.).color(p.muted)).wrap())
                    .on_hover_text(reason);
            }
            if open && matches!(s(continuation, "kind"), "wait" | "waiting") {
                let mut steps = Vec::new();
                let mut names: Vec<_> = continuation["on_events"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(|v| {
                        let Some((id, revision)) = v.strip_prefix("human_request:").and_then(|h| h.rsplit_once('@')) else {
                            return wake_event_name(v);
                        };
                        let Some(request) = self.records("human_requests").iter()
                            .find(|r| r["reference"]["id"] == id && r["body"]["work"] == self.work) else {
                            return v.to_owned();
                        };
                        let title = s(&request["body"], "title");
                        let (condition, detail) = if request["body"]["requester"] == person {
                            ("human return", format!("Waiting for a human update on {title} (selected edition {revision})."))
                        } else if let Some(seen) = part["peer_request_cursors"][id].as_i64() {
                            ("outside step changes", format!("Following {title} after edition {seen}. A new edition gives this peer the register status, not the human’s report."))
                        } else {
                            return v.to_owned();
                        };
                        steps.push((id.to_owned(), title.to_owned(), detail));
                        condition.to_owned()
                    })
                    .collect();
                names.extend(peer_wakes(continuation, |id| self.label(id)));
                let mut triggers = if names.is_empty() {
                    "any new arrival".into()
                } else {
                    names.join(" or ")
                };
                if let Some(at) = continuation["wake_at_unix"].as_i64() {
                    let relative = if at > now {
                        format!("in {}", age(at - now))
                    } else {
                        format!("{} ago", age(now.saturating_sub(at)))
                    };
                    triggers.push_str(&format!(" or {} ({relative})", time_label(at)));
                }
                small_text(ui, format!("Wake conditions · {triggers}"));
                for (id, title, detail) in steps {
                    let label = format!("{} ↗", preview_text(&title, 54));
                    if text_action(ui, &label).on_hover_text(format!("{detail}\nOpen the current request in Needs you.")).clicked() {
                        self.show_human_request(&id);
                    }
                }
            }
            if let Some(last) = self
                .character_decisions
                .iter()
                .rev()
                .find(|d| d["work"] == self.work && d["actor"] == person)
            {
                let stamp = s(last, "accepted_utc");
                let date = if last["accepted"]
                    .as_i64()
                    .is_some_and(|t| t.div_euclid(86400) == now.div_euclid(86400))
                {
                    stamp.get(11..16)
                } else {
                    stamp.get(..16)
                };
                let label = date.map_or_else(
                    || "Latest decision".to_owned(),
                    |t| format!("Latest decision · {t} UTC"),
                );
                if text_action(ui, &label).on_hover_text(stamp).clicked() {
                    self.open_resource(ui.ctx(), format!("experience:{}@1", s(last, "invocation")));
                }
            }
        }
        self.last_tool_result(ui, person, now);
    }
}

fn draw_trace(ui: &mut Ui, samples: &VecDeque<(i64, u64)>, color: Color32) {
    let (Some(&(first_time, first_bytes)), Some(&(last_time, last_bytes))) =
        (samples.front(), samples.back())
    else {
        return;
    };
    if last_time <= first_time || last_bytes <= first_bytes {
        return;
    }
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 23.), egui::Sense::hover());
    let area = rect.shrink2(egui::vec2(2., 3.));
    let painter = ui.painter();
    painter.hline(
        area.x_range(),
        area.bottom(),
        Stroke::new(1.0_f32, theme::palette(ui).hover),
    );
    let points = samples
        .iter()
        .map(|(time, bytes)| {
            let x = (*time - first_time) as f32 / (last_time - first_time) as f32;
            let y = (*bytes - first_bytes) as f32 / (last_bytes - first_bytes) as f32;
            egui::pos2(
                area.left() + x * area.width(),
                area.bottom() - y * area.height(),
            )
        })
        .collect();
    painter.add(egui::Shape::line(points, Stroke::new(1.6_f32, color)));
    painter.circle_filled(area.right_top(), 2., color);
    response.on_hover_text(format!(
        "Observed response-stream bytes · {} to {} B in {}",
        number(first_bytes),
        number(last_bytes),
        age(last_time - first_time)
    ));
}

fn preview_text(source: &str, limit: usize) -> String {
    let mut text = String::new();
    let mut chars = 0;
    for word in source.split_whitespace() {
        if !text.is_empty() {
            if chars == limit {
                text.push('…');
                break;
            }
            text.push(' ');
            chars += 1;
        }
        for c in word.chars() {
            if chars == limit {
                text.push('…');
                return text;
            }
            text.push(c);
            chars += 1;
        }
    }
    text
}

enum EventAction {
    CommandReceipt(String),
    Agreement(String),
    Open(String),
    Package(String),
    Finding { event: i64, digest: String },
    SourceFile {
        source: String,
        object: String,
        name: String,
    },
    Profile(String),
    Address(String),
    Reply(String, String, String),
    Request(String),
    PacketChanges { event: i64, edition: String, work: String },
    Receipt(i64),
    Rejection(i64),
    Expand(Option<i64>),
}

fn problems_badge(ui: &mut Ui, count: usize, active: bool) -> egui::Response {
    let warm = theme::palette(ui).ink(theme::ACCENT);
    let label = counted(count as u64, "problem", "problems");
    egui::Frame::new()
        .fill(warm.gamma_multiply(if active { 0.22 } else { 0.12 }))
        .stroke(Stroke::new(
            0.75_f32,
            warm.gamma_multiply(if active { 0.55 } else { 0.30 }),
        ))
        .inner_margin(egui::Margin::symmetric(6, 2))
        .corner_radius(6)
        .show(ui, |ui| {
            ui.label(
                RichText::new(label)
                    .size(theme::SMALL_TEXT)
                    .color(warm),
            );
        })
        .response
        .interact(egui::Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(if active {
            "Showing problems · click to return to highlights"
        } else {
            "Filter timeline to problem events"
        })
}

impl App {
    fn sync_search_labels(&mut self) {
        self.live_board.person_labels.clear();
        if self.live_board.search.trim().is_empty() {
            return;
        }
        let Some(personas) = self.snapshot.status["personas"].as_array() else {
            return;
        };
        for r in personas {
            let id = s(&r["body"], "id");
            let label = s(&r["body"], "label");
            if !id.is_empty() && !label.is_empty() {
                self.live_board
                    .person_labels
                    .insert(id.to_owned(), label.to_lowercase());
            }
        }
    }

    fn live_timeline(&mut self, ui: &mut Ui, people: &[String], wide: bool) {
        let p = theme::palette(ui);
        self.sync_search_labels();
        self.live_board.index(&self.events);
        let problems = self
            .events
            .iter()
            .filter(|e| e["work"] == self.work && is_problem_event(e))
            .count();
        egui::Frame::new()
            .fill(p.field)
            .stroke(Stroke::new(1.0_f32, p.border))
            .corner_radius(7)
            .inner_margin(11)
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                if wide {
                    ui.horizontal_wrapped(|ui| {
                        theme::glyph(ui, Icon::Activity, p.ink(theme::ACCENT));
                        ui.label(RichText::new("Timeline").size(17.).strong());
                        small_text(
                            ui,
                            counted(self.live_board.matches.len() as u64, "event", "events"),
                        );
                        if problems > 0
                            && problems_badge(ui, problems, self.live_board.filter == Filter::Problems)
                                .clicked()
                        {
                            self.live_board.filter = if self.live_board.filter == Filter::Problems {
                                Filter::Highlights
                            } else {
                                Filter::Problems
                            };
                            self.live_board.reset_filter();
                            self.live_board.index(&self.events);
                        }
                    });
                    ui.add_space(4.);
                } else if problems > 0 || !self.live_board.matches.is_empty() {
                    ui.horizontal_wrapped(|ui| {
                        small_text(
                            ui,
                            counted(self.live_board.matches.len() as u64, "event", "events"),
                        );
                        if problems > 0
                            && problems_badge(ui, problems, self.live_board.filter == Filter::Problems)
                                .clicked()
                        {
                            self.live_board.filter = if self.live_board.filter == Filter::Problems {
                                Filter::Highlights
                            } else {
                                Filter::Problems
                            };
                            self.live_board.reset_filter();
                            self.live_board.index(&self.events);
                        }
                    });
                    ui.add_space(2.);
                }
                let before = (
                    self.live_board.filter,
                    self.live_board.person.clone(),
                    self.live_board.search.clone(),
                );
                let end = ui.horizontal_wrapped(|ui| {
                    let name = Filter::OPTIONS
                        .iter()
                        .find(|(f, _)| *f == self.live_board.filter)
                        .unwrap()
                        .1;
                    egui::ComboBox::from_id_salt("live-event-type")
                        .width(124.)
                        .selected_text(name)
                        .show_ui(ui, |ui| {
                            for (filter, name) in Filter::OPTIONS {
                                ui.selectable_value(&mut self.live_board.filter, filter, name);
                            }
                        });
                    let person = if self.live_board.person.is_empty() {
                        "Everyone".to_owned()
                    } else {
                        self.label(&self.live_board.person).to_owned()
                    };
                    egui::ComboBox::from_id_salt("live-event-person")
                        .width(105.)
                        .selected_text(excerpt(&person, 18))
                        .show_ui(ui, |ui| {
                            ui.selectable_value(
                                &mut self.live_board.person,
                                String::new(),
                                "Everyone",
                            );
                            for id in people {
                                let name = self.label(id).to_owned();
                                ui.selectable_value(&mut self.live_board.person, id.clone(), name);
                            }
                        });
                    let search_w = (ui.available_width() - 135.).clamp(110., 190.);
                    ui.add(
                        egui::TextEdit::singleline(&mut self.live_board.search)
                            .hint_text("Search timeline…")
                            .desired_width(search_w),
                    );
                    if !self.live_board.search.is_empty()
                        && ui
                            .small_button("×")
                            .on_hover_text("Clear timeline search")
                            .clicked()
                    {
                        self.live_board.search.clear();
                    }
                    if before.0 != self.live_board.filter
                        || before.1 != self.live_board.person
                        || before.2 != self.live_board.search
                    {
                        self.sync_search_labels();
                        self.live_board.reset_filter();
                    }
                    self.live_board.follow_control(ui, &self.events, self.cursor)
                }).inner;
                ui.separator();
                self.current_reply_area(ui);
                let start = end.saturating_sub(self.live_board.limit);
                let mut scroll = egui::ScrollArea::vertical()
                    .id_salt(("live-event-rows", &self.work))
                    .min_scrolled_height(0.)
                    .auto_shrink([false, false]);
                if std::mem::take(&mut self.live_board.jump_to_latest) {
                    scroll = scroll.vertical_scroll_offset(0.);
                }
                let mut action = None;
                let result = scroll.show(ui, |ui| {
                    if end == 0 {
                        ui.add_space(14.);
                        if let Some(hold) = self.live_board.hold.filter(|_| !self.live_board.matches.is_empty()) {
                            ui.strong(format!("No matching events through #{}", hold.at));
                            ui.weak("Use Next event to read the first later match, or Return to latest to follow the feed.");
                            return;
                        }
                        ui.strong("No events in this view");
                        if self.live_board.filter == Filter::All
                            && self.live_board.person.is_empty()
                            && self.live_board.search.trim().is_empty()
                        {
                            ui.weak("Activity will appear here when the runtime records an event.");
                        } else if ui.link("Show all events").clicked() {
                            self.live_board.filter = Filter::All;
                            self.live_board.person.clear();
                            self.live_board.search.clear();
                            self.live_board.reset_filter();
                        }
                        return;
                    }
                    let mut previous_date = None;
                    for i in self.live_board.matches[start..end].iter().rev() {
                        let event = &self.events[*i];
                        let date = s(event, "created_utc").get(..10).unwrap_or("");
                        if !date.is_empty() && previous_date != Some(date) {
                            ui.add_space(4.);
                            small_text(ui, format!("{date}   UTC"));
                            ui.add_space(1.);
                            previous_date = Some(date);
                        }
                        ui.push_id(event["event"].as_i64(), |ui| {
                            if let Some(selected) = self.timeline_event(ui, event) {
                                action = Some(selected);
                            }
                        });
                        ui.separator();
                    }
                    if start > 0
                        && ui
                            .button(format!("Show {} earlier", PAGE.min(start)))
                            .clicked()
                    {
                        self.live_board.limit = self.live_board.limit.saturating_add(PAGE);
                    }
                });
                if self.live_board.hold.is_none() && result.state.offset.y > 32. {
                    self.live_board.hold = Some(Hold::new(self.cursor, self.cursor));
                }
                match action {
                    Some(EventAction::CommandReceipt(reference)) => {
                        let cmd = self.command_bench.locate(reference);
                        self.command(ui.ctx(),cmd);
                    }
                    Some(EventAction::Open(reference)) => self.open_resource(ui.ctx(), reference),
                    Some(EventAction::Agreement(reference)) => self.show_agreements(Some(reference)),
                    Some(EventAction::Package(reference)) => self.open_issued_package(ui.ctx(), &reference),
                    Some(EventAction::Finding { event, digest }) => self.open_finding_notice(ui.ctx(), event, &digest),
                    Some(EventAction::SourceFile { source, object, name }) => {
                        self.open_named_resource(ui.ctx(), object, Some((source, name)))
                    }
                    Some(EventAction::Profile(person)) => self.show_person(&person),
                    Some(EventAction::Address(person)) => self.address_in_live(&person),
                    Some(EventAction::Reply(person, reference, quote)) => {
                        self.reply_in_live(&person, &reference, &quote)
                    }
                    Some(EventAction::Request(id)) => self.show_human_request(&id),
                    Some(EventAction::PacketChanges { event, edition, work }) => self.open_packet_changes(ui.ctx(), event, &edition, &work),
                    Some(EventAction::Receipt(seq)) => self.open_message_receipt(ui.ctx(), seq),
                    Some(EventAction::Rejection(seq)) => self.open_rejection(ui.ctx(), seq),
                    Some(EventAction::Expand(seq)) => {
                        if seq.is_some() {
                            self.live_board.hold.get_or_insert(Hold::new(self.cursor, self.cursor));
                        }
                        self.live_board.expanded = seq;
                    }
                    None => {}
                }
            });
    }

    pub(super) fn feedback_title<'a>(&'a self, event: &'a Value, reference: &str) -> &'a str {
        if let Some(title) = event["body"]["delivery_title"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
        {
            return title;
        }
        let issue = self.home_index.delivery_issue(reference).and_then(|seq| {
            self.events
                .binary_search_by_key(&seq, |row| row["event"].as_i64().unwrap_or(0))
                .ok()
        });
        if let Some(title) = issue
            .and_then(|i| self.events[i]["body"]["title"].as_str())
            .filter(|s| !s.trim().is_empty())
        {
            return title;
        }
        self.records("deliveries")
            .iter()
            .find(|d| inbox::handle(d) == reference)
            .map_or("", |d| s(&d["body"], "title"))
    }

    fn timeline_event(&self, ui: &mut Ui, event: &Value) -> Option<EventAction> {
        let p = theme::palette(ui);
        let seq = event["event"].as_i64().unwrap_or(0);
        let kind = s(event, "kind");
        let body = &event["body"];
        let result = &event["tool_outcome"];
        let actor = s(event, "actor");
        let runtime = actor == "runtime" && operator_desk::author(event).is_none();
        let persona = event["invocation"].is_string() && !runtime;
        let who = self.event_author(event);
        let tint = if persona {
            p.ink(self.color(actor))
        } else if runtime {
            p.muted
        } else {
            p.accent
        };
        let heading = self.event_heading(event);
        let reference = || format!("experience:event-{seq}@1");
        let accent = timeline_accent(event, p);
        let mut action = None;
        let row = egui::Frame::new()
            .fill(accent.map_or(Color32::TRANSPARENT, |c| c.gamma_multiply(0.04)))
            .corner_radius(4)
            .inner_margin(egui::Margin {
                left: if accent.is_some() { 10 } else { 0 },
                right: if accent.is_some() { 4 } else { 0 },
                top: 3,
                bottom: 3,
            })
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal_top(|ui| {
            if persona {
                if avatar(ui, &who, tint, 26.)
                    .on_hover_text(format!("Open {who}"))
                    .clicked()
                {
                    action = Some(EventAction::Profile(actor.into()));
                }
            } else {
                let (r, _) = ui.allocate_exact_size(egui::vec2(26., 26.), egui::Sense::hover());
                ui.painter().circle_filled(r.center(), 13., p.panel);
                theme::paint_icon(
                    ui.painter(),
                    r.shrink(5.),
                    if runtime {
                        Icon::Activity
                    } else {
                        Icon::People
                    },
                    tint,
                );
            }
            ui.vertical(|ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_top(|ui| {
                    let time_width = 62.;
                    let info_width =
                        (ui.available_width() - time_width - ui.spacing().item_spacing.x).max(26.);
                    ui.allocate_ui_with_layout(
                        egui::vec2(info_width, 0.),
                        egui::Layout::left_to_right(egui::Align::Center).with_main_wrap(true),
                        |ui| {
                            ui.set_min_width(info_width);
                            if self.live_board.hold.is_some_and(|h| h.at == seq) {
                                theme::badge(ui, &format!("#{seq}"), p.accent);
                            }
                            ui.label(RichText::new(&who).size(14.).strong().color(tint))
                                .on_hover_text(actor);
                            ui.label(RichText::new(heading).size(13.).color(p.muted));
                        },
                    );
                    let stamp = time_label(event["created"].as_i64().unwrap_or(0));
                    let timestamp = ui
                        .add(
                            egui::Button::new(
                                RichText::new(stamp.trim_end_matches(" UTC"))
                                    .monospace()
                                    .size(11.)
                                    .color(p.muted),
                            )
                            .small()
                            .frame(false),
                        )
                        .on_hover_text(format!("Event #{seq} · {} · open saved event", s(event, "created_utc")));
                    timestamp.context_menu(|ui| {
                        ui.small(format!("Event #{seq}"));
                        if ui.button("Copy event address").clicked() {
                            ui.ctx().copy_text(reference());
                            ui.close();
                        }
                    });
                    if timestamp.clicked() {
                        action = Some(EventAction::Open(reference()));
                    }
                });
                if matches!(kind, "agreement_proposed" | "agreement_response") {
                    if let Some(edition) = body["agreement"].as_str().or(body["reference"].as_str()) {
                        if text_action(ui, "Read agreement edition").clicked() { action=Some(EventAction::Agreement(edition.into())); }
                    }
                }
                if let Some(package) = feedback_reference(event) {
                    let title = self.feedback_title(event, package);
                    if live_composer::feedback_link(ui, title, package, 3).clicked() {
                        action = Some(EventAction::Package(package.into()));
                    }
                }
                let text = event_text(event);
                let original = matches!(kind, "reply" | "message" | "user_message")
                    .then(|| body["text"].as_str()).flatten().filter(|v| !v.is_empty());
                let expanded = self.live_board.expanded == Some(seq);
                let limit = if ui.available_width() < 400. {
                    145
                } else {
                    220
                };
                let full_text = text.lines().nth(1).is_some() || text.chars().nth(limit).is_some();
                if !text.is_empty() {
                    if expanded {
                        if let Some(original) = original {
                            let id = egui::Id::new(("message-edition", &self.root, seq, s(event, "digest")));
                            document::message_edition(ui, id, original, !full_text);
                        } else {
                            document::message_markdown(ui, text);
                        }
                    } else {
                        let key = egui::Id::new(("timeline-message-preview", kind, s(event, "digest"), limit));
                        let preview = ui.ctx().data_mut(|cache| {
                            cache.get_temp_mut_or_insert_with(key, || document::excerpt(text, limit)).clone()
                        });
                        ui.add(
                            egui::Label::new(RichText::new(preview).size(14.))
                                .wrap(),
                        );
                    }
                    if let Some(r) = self.message_editions(ui, text) {
                        action = Some(if r.starts_with("delivery:") { EventAction::Package(r) } else { EventAction::Open(r) });
                    }
                }
                if let Some(file) = result["file_reference"].as_str() {
                    let path = result["file_path"].as_str().unwrap_or(file);
                    let (tag, tag_color) = ecosystem::format_pill(path);
                    ui.horizontal(|ui| {
                        theme::glyph(ui, Icon::Files, p.ink(tag_color));
                        theme::badge(ui, tag, tag_color);
                        if ui
                            .add(
                                egui::Label::new(RichText::new(path).color(p.accent).size(13.))
                                    .truncate()
                                    .sense(egui::Sense::click()),
                            )
                            .on_hover_text(format!("{path}\n{file}"))
                            .clicked()
                        {
                            action = Some(EventAction::Open(file.into()));
                        }
                    });
                }
                if let Some(page) = result.get("register_page") {
                    if let Some(reference) = outside_lookup::show(ui, self, event, page) {
                        action = Some(EventAction::Open(reference));
                    }
                }
                if let Some(path) = result["local_launcher"]["path"].as_str() {
                    egui::CollapsingHeader::new("Configured program launcher").id_salt(("local-launcher", seq)).show(ui, |ui| {
                        ui.monospace(path);
                        if let Some(hash) = result["local_launcher"]["sha256_before_launch"].as_str() {
                            ui.small(format!("SHA-256 before launch: {hash}"));
                        }
                        ui.weak("Process status refers to the launcher. The receipt does not enumerate the files or services its child used.");
                    });
                }
                if let Some(inputs) = result["project_inputs"].as_object() {
                    egui::CollapsingHeader::new(format!("Project inputs · {}", inputs.len())).id_salt(("staged-inputs", seq)).show(ui, |ui| {
                        ui.weak("Observed before launch. Later edits in the shared directory do not change these input bytes.");
                        for (name, input) in inputs {
                            let Some(object) = input["object"].as_str() else { continue; };
                            let (tag, tag_color) = ecosystem::format_pill(name);
                            ui.horizontal_wrapped(|ui| {
                                theme::badge(ui, tag, tag_color);
                                if ui.link(name).on_hover_text(s(input, "reference")).clicked() {
                                    action = Some(EventAction::SourceFile { source: s(result,"receipt").into(), object: object.into(), name: name.clone() });
                                }
                                ui.small(match s(input,"staging") { "created" => "Created", "present_identical" => "Already present · identical", _ => "Recorded input" });
                            });
                        }
                    });
                }
                if let Some((run, files)) = captured_files(event) {
                    egui::CollapsingHeader::new(format!("Captured files · {}", files.len()))
                        .id_salt(("command-outputs", seq))
                        .default_open(self.live_board.filter == Filter::Files)
                        .show(ui, |ui| {
                            ui.small("Working files saved with this run");
                            for (name, file) in files {
                                let Some(object) = file["object"].as_str() else { continue };
                                let (tag, tag_color) = ecosystem::format_pill(name);
                                ui.horizontal_wrapped(|ui| {
                                    theme::glyph(ui, Icon::Files, p.ink(tag_color));
                                    theme::badge(ui, tag, tag_color);
                                    if ui.link(name).on_hover_text(format!("{run}\n{object}")).clicked() {
                                        action = Some(EventAction::SourceFile {
                                            source: run.into(), object: object.into(), name: name.clone(),
                                        });
                                    }
                                    if let Some(bytes) = file["bytes"].as_u64() {
                                        ui.weak(RichText::new(size(bytes)).small());
                                    }
                                });
                            }
                        });
                }
                if let (Some(zip), Some(manifest)) = (result["captured_zip"].as_str(), result["member_manifest"].as_str()) {
                    ui.horizontal_wrapped(|ui| {
                        if text_action(ui, "Inspect captured ZIP").clicked() {
                            action = Some(EventAction::SourceFile { source: s(result, "result").into(), object: zip.into(), name: "Project.zip".into() });
                        }
                        if text_action(ui, "Member checksums").clicked() { action = Some(EventAction::Open(manifest.into())); }
                        ui.small("Review copy · not an issued delivery");
                    });
                }
                if let Some(url) = result["requested_url"].as_str() {
                    let final_url = result["final_url"].as_str().unwrap_or(url);
                    ui.add(egui::Label::new(RichText::new(final_url).small()).truncate())
                        .on_hover_text(if url == final_url { url.to_owned() } else { format!("Requested: {url}\nReturned by: {final_url}") });
                    ui.horizontal_wrapped(|ui| {
                        if let Some(object) = result["retrieved_object"].as_str() {
                            if text_action(ui, "Inspect returned file").on_hover_text(object).clicked() {
                                action = Some(EventAction::Open(object.into()));
                            }
                        }
                        if let Some(n) = result["received_bytes"].as_u64() { ui.small(size(n)); }
                        if let Some(t) = result["content_type"].as_str() { ui.small(format!("Server type: {t}")); }
                    });
                }
                if human_file_count(event) > 0 {
                    let source = reference();
                    if let Some((object, name)) =
                        super::overview::source_file_links(ui, &body["attachments"], &source)
                    {
                        action = Some(EventAction::SourceFile { source, object, name });
                    }
                }
                if let (Some(view), Some(files)) = (result["project_view"].as_str(), result["open_sources"].as_array()) {
                    if !files.is_empty() {
                        egui::CollapsingHeader::new("Working sources")
                            .id_salt(("working-sources", seq)).show(ui, |ui| {
                            ui.weak("Frozen for this persona’s later decisions. Open a name to inspect the complete captured file.");
                            for f in files {
                                let (Some(name), Some(object)) = (f["path"].as_str(), f["reference"].as_str()) else {continue};
                                let (tag, tag_color) = ecosystem::format_pill(name);
                                ui.horizontal_wrapped(|ui| {
                                    theme::glyph(ui, Icon::Files, p.ink(tag_color));
                                    theme::badge(ui, tag, tag_color);
                                    if ui.link(name).on_hover_text(object).clicked() {
                                        action = Some(EventAction::SourceFile {source:view.into(), object:object.into(), name:name.into()});
                                    }
                                    if f["start"] == 0 && f["end"] == f["bytes"] {
                                        ui.small(format!("Whole file · {} B", f["bytes"]));
                                    } else {
                                        ui.small(format!("Bytes {}–{} of {} · end exclusive", f["start"], f["end"], f["bytes"]));
                                    }
                                });
                            }
                        });
                    }
                }
                ui.horizontal_wrapped(|ui| {
                    if (full_text || original.is_some())
                        && text_action(ui, if expanded { "Show less" } else if full_text { "Read more" } else { "Read original" })
                            .clicked()
                    {
                        action = Some(EventAction::Expand(if expanded { None } else { Some(seq) }));
                    }
                    if persona && event["target"] == "user" && matches!(kind, "message" | "reply") {
                        if text_action(ui, "Reply").clicked() {
                            action = Some(EventAction::Reply(
                                actor.into(),
                                reference(),
                                document::excerpt(text, 180),
                            ));
                        }
                    } else if persona
                        && matches!(
                            kind,
                            "message" | "reply" | "request_reply" | "requester_message"
                        )
                        && self.records("participation").iter().any(|r| {
                            r["body"]["work"] == self.work && r["body"]["persona"] == actor
                        })
                        && text_action(ui, &format!("Message {who}")).clicked()
                    {
                        action = Some(EventAction::Address(actor.into()));
                    }
                    let peer = message_receipt::is_peer_message(event);
                    if peer || (kind == "user_message" && event["invocation"].is_null()) {
                        let label = if peer { "Peer exchange" } else if feedback_reference(event).is_some() {
                            "Feedback receipt"
                        } else {
                            "Delivery status"
                        };
                        if text_action(ui, label).clicked() {
                            action = Some(EventAction::Receipt(seq));
                        }
                    }
                    if kind == "explicit_resume" && event["invocation"].is_null() && text_action(ui, "Decision request receipt").clicked() {
                        action = Some(EventAction::Receipt(seq));
                    }
                    if kind == "decision_rejected" && text_action(ui, "Inspect rejected response").clicked() {
                        action = Some(EventAction::Rejection(seq));
                    }
                    if let Some(reference) = event["failed_call"]["receipt"].as_str() {
                        if text_action(ui, "Provider receipt").on_hover_text(reference).clicked() {
                            action = Some(EventAction::Open(reference.into()));
                        }
                    }
                    if let Some(parent) = body["reply_to"].as_str() {
                        if text_action(ui, "In reply to")
                            .on_hover_text(parent)
                            .clicked()
                        {
                            action = Some(EventAction::Open(parent.into()));
                        }
                    }
                    if matches!(
                        kind,
                        "human_request"
                            | "human_request_packet"
                            | "human_request_progress"
                            | "human_request_withdrawn"
                            | "user_message"
                    ) {
                        if let Some(id) = body["human_request"]
                            .as_str()
                            .or(body["reference"].as_str())
                            .and_then(|r| r.strip_prefix("human_request:"))
                            .and_then(|r| r.rsplit_once('@'))
                            .map(|(id, _)| id)
                        {
                            if kind == "human_request_packet" {
                                if let Some(edition) = body["reference"].as_str() {
                                    if text_action(ui, "Packet changes at issue").on_hover_text(edition).clicked() {
                                        action = Some(EventAction::PacketChanges { event: seq, edition: edition.into(), work: s(event, "work").into() });
                                    }
                                }
                            }
                            if text_action(ui, "Current request →").on_hover_text("Open the latest status and materials, not the historical edition").clicked() {
                                action = Some(EventAction::Request(id.into()));
                            }
                        }
                    }
                    if kind == "tool_result" {
                        if let Some(run) = result["receipt"].as_str().filter(|r|r.starts_with("command_run:")) {
                            if ui.add_enabled(!self.busy, egui::Link::new("Inputs & outputs")).clicked() {
                                action = Some(EventAction::CommandReceipt(run.into()));
                            }
                        }
                        if let Some(pdf) = result["pdf"].as_str() {
                            if text_action(ui, "Open printed PDF").clicked() {
                                action = Some(EventAction::Open(pdf.into()));
                            }
                        }
                        if let Some(image) = result["page_image"].as_str() {
                            if text_action(ui, "Open rendered page").clicked() {
                                action = Some(EventAction::Open(image.into()));
                            }
                        }
                        if let Some(result) = result["result"].as_str() {
                            if text_action(ui, "Tool receipt").clicked() {
                                action = Some(EventAction::Open(result.into()));
                            }
                        }
                    }
                    if kind == "package_review" {
                        if let Some(verdict) = body["verdict"].as_str() {
                            let color = match verdict {
                                "concern" => theme::ACCENT,
                                "supported" => TEAL,
                                _ => p.muted,
                            };
                            theme::badge(ui, &title(verdict), color);
                        }
                        if text_action(ui, "Read finding").on_hover_text("Read the published finding and the exact subject it assessed").clicked() {
                            action = Some(EventAction::Finding { event: seq, digest: s(event, "digest").into() });
                        }
                    }
                    if matches!(kind, "request_delivery" | "delivery" | "delivery_check") {
                        if let Some(package) =
                            body["delivery"].as_str().or(body["reference"].as_str())
                        {
                            if text_action(ui, "Open package").clicked() {
                                action = Some(EventAction::Package(package.into()));
                            }
                        }
                    }
                });
            });
                });
            });
        if let Some(bar_color) = accent {
            let r = row.response.rect;
            ui.painter().line_segment(
                [
                    r.left_top() + egui::vec2(2.0_f32, 4.0_f32),
                    r.left_bottom() + egui::vec2(2.0_f32, -4.0_f32),
                ],
                Stroke::new(2.5_f32, bar_color),
            );
        }
        action
    }

    pub(super) fn event_author(&self, event: &Value) -> String {
        let actor = s(event, "actor");
        if let Some(name) = operator_desk::author(event) {
            format!("Operator {name}")
        } else if actor == "runtime" {
            "Runtime".into()
        } else if event["invocation"].is_string() {
            self.label(actor).to_owned()
        } else {
            actor.to_owned()
        }
    }

    pub(super) fn event_heading(&self, event: &Value) -> String {
        let kind = s(event, "kind");
        let body = &event["body"];
        let target = match recipient(event) {
            "user" => "the workspace inbox",
            "*" => "everyone",
            who => self.label(who),
        };
        if feedback_reference(event).is_some() {
            return format!("left package feedback for {target}");
        }
        if kind == "user_message" && s(body, "text").trim().is_empty() {
            let files = human_file_count(event);
            if files > 0 {
                return format!("sent {} to {target}", counted(files as u64, "file", "files"));
            }
        }
        match kind {
            "message" | "user_message" | "requester_message" | "request_message_sent" => {
                format!("sent a message to {target}")
            }
            "reply" | "request_reply" => format!("replied to {target}"),
            "initialization_note" => "recorded an initialization note".into(),
            "human_request" => "asked for outside help".into(),
            "human_request_packet" => "issued files for the outside step".into(),
            "human_request_progress" => "updated a request".into(),
            "human_role_changed" if body["state"] == "left" => "left their task role".into(),
            "human_role_changed" if body["role"] == "owner" => "recorded their part as task owner".into(),
            "human_role_changed" => "recorded their contribution".into(),
            "human_request_withdrawn" => "withdrew a request".into(),
            "invitation" => format!("invited {target}"),
            "invitation_response" if body["accept"] == true => "accepted the invitation".into(),
            "invitation_response" if body["accept"] == false => "declined the invitation".into(),
            "agreement_proposed" => "proposed agreement terms".into(),
            "agreement_response" => match s(body,"position") {
                "endorse" => "endorsed the terms", "dissent" => "dissented from the terms", "withdraw" => "withdrew a position", _ => "responded to the terms",
            }.into(),
            "commitment_changed" => "updated a commitment".into(),
            "contribution_proposal" => format!("proposed a contribution to {target}"),
            "participation_left" => "left the activity".into(),
            "outcome_changed" => "updated an outcome".into(),
            "delivery" if event["target"] == "*" => "announced a delivery".into(),
            "delivery" => format!("delivered a package to {target}"),
            "delivery_check" => "checked an issued package".into(),
            "request_delivery" => format!("returned a delivery to {target}"),
            "package_review" if event["target"] != "*" && body["delivery"].is_string() => format!("returned a finding to {target}"),
            "package_review" => "reviewed a package".into(),
            "user_acceptance" if body["decision"]["accepted"] == true => {
                "accepted a delivery".into()
            }
            "user_acceptance" if body["decision"]["accepted"] == false => {
                "requested delivery changes".into()
            }
            "asset_feedback" => "shared feedback on a file".into(),
            "provider_failure" => format!("reported a provider failure for {target}"),
            "decision_rejected" => format!("rejected a decision from {target}"),
            "explicit_resume" => format!("requested a decision from {target}"),
            "requirements_amended" => "amended the brief".into(),
            "activity_dissolved" => "ended the activity".into(),
            "activity_reopened" => "reopened the activity".into(),
            "tool_result" => {
                let result = &event["tool_outcome"];
                let tool = s(body, "tool");
                match (
                    tool,
                    result["file_reference"].is_string(),
                    s(result, "label"),
                ) {
                    ("workspace.bundle", _, label) => format!("project capture · {label}"),
                    ("web.fetch", _, label) => format!("requested a source · {label}"),
                    ("document.render_pdf", _, label) if result["page_image"].is_string() => {
                        label.replacen("Rendered", "rendered", 1)
                    }
                    ("document.print_html", _, label) if result["pdf"].is_string() => {
                        label.replacen("Printed", "printed", 1)
                    }
                    ("human.requests", _, label) => format!("checked outside steps · {label}"),
                    ("asset.register", true, _) => "registered a file".into(),
                    ("asset.save", true, _) => "saved a file revision".into(),
                    ("asset.import", true, _) => "imported a file".into(),
                    ("asset.organize", true, _) => "updated a file record".into(),
                    (_, true, _) => format!("retained a file with {tool}"),
                    (_, _, "" | "Recorded") => format!("used {tool}"),
                    ("asset.read" | "persona.read", _, label) => format!("used {tool} · {label}"),
                    (_, _, result) => format!("{tool} · {result}"),
                }
            }
            _ => requested_activities::label(kind)
                .map_or_else(|| title(kind), |(name, _)| name.into()),
        }
    }
}

pub(super) fn event_text(event: &Value) -> &str {
    let body = &event["body"];
    if event["kind"] == "human_role_changed" {
        return s(body, "note");
    }
    if event["kind"] == "delivery_check" {
        return s(body, "purpose");
    }
    if let Some(summary) = event["failed_call"]["summary"].as_str() {
        return summary;
    }
    if event["kind"] == "delivery" && body["record"]["title"].is_string() {
        return s(&body["record"], "title");
    }
    if event["kind"] == "user_acceptance" {
        return s(&body["decision"], "reason");
    }
    if event["kind"] == "tool_result" {
        return s(&event["tool_outcome"], "error");
    }
    [
        "text",
        "title",
        "description",
        "commitment",
        "contribution",
        "reason",
        "action",
        "error",
        "criterion",
    ]
    .into_iter()
    .find_map(|key| body[key].as_str().filter(|v| !v.is_empty()))
    .unwrap_or("")
}

fn text_action(ui: &mut Ui, name: &str) -> egui::Response {
    ui.link(RichText::new(name).size(12.))
}
