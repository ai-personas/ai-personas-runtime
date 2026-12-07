//! ⌘K Command & Jump Palette: jump to any persona, work, outcome, delivery,
//! or urgent need (sets Focus), or invoke Stage commands without menus.
use super::{
    model::{clip, outcome_is_withdrawn, Need, NeedKind, NowState, StageModel},
    state_color,
    stream::DockMode,
    Action, Actions, Focus, Tool, View,
};
use crate::desktop::{design, theme};
use eframe::egui::{
    self, Color32, CornerRadius, FontId, Pos2, Rect, RichText, Shape, Stroke, StrokeKind,
};
use std::borrow::Cow;

pub(crate) const SHORTCUT: egui::KeyboardShortcut =
    egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, egui::Key::K);
const INPUT: &str = "stage-palette-input";
const MAX_RESULTS: usize = 64;
const UNFILTERED_NEEDS_QUOTA: usize = 8;
const UNFILTERED_PERSONAS_QUOTA: usize = 12;
const UNFILTERED_WORKS_QUOTA: usize = 6;
const UNFILTERED_DELIVERIES_QUOTA: usize = 10;
const UNFILTERED_OUTCOMES_QUOTA: usize = 8;

const TEAL: Color32 = Color32::from_rgb(103, 198, 185);
const PURPLE: Color32 = Color32::from_rgb(172, 150, 221);
const CORAL: Color32 = Color32::from_rgb(237, 133, 130);

struct SearchCache {
    generation: u64,
    query: String,
    rows: Vec<Row>,
    total_matches: usize,
}

#[derive(Default)]
pub(crate) struct State {
    pub open: bool,
    query: String,
    cursor: usize,
    cache: Option<SearchCache>,
}

impl State {
    pub(crate) fn toggle(&mut self) {
        self.open = !self.open;
        self.query.clear();
        self.cursor = 0;
    }

    fn ensure_cache(&mut self, view: &View) {
        let generation = view.model.records_generation;
        if self
            .cache
            .as_ref()
            .is_some_and(|c| c.generation == generation && c.query == self.query)
        {
            return;
        }
        let (rows, total_matches) = build_results(view, &self.query);
        self.cache = Some(SearchCache {
            generation,
            query: self.query.clone(),
            rows,
            total_matches,
        });
    }
}

#[derive(Clone)]
enum Pick {
    Focus(Focus),
    Act(Action),
    FocusAndAct(Focus, Action),
}

#[derive(Clone, Copy)]
enum StatusTone {
    State(NowState),
    Green,
    Teal,
    Amber,
    Coral,
    Muted,
}

impl StatusTone {
    fn color(self, p: theme::Palette) -> Color32 {
        match self {
            Self::State(s) => state_color(s, p),
            Self::Green => theme::GREEN,
            Self::Teal => TEAL,
            Self::Amber => p.amber,
            Self::Coral => CORAL,
            Self::Muted => p.muted,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Category {
    Persona,
    Work,
    Outcome,
    Delivery,
    Need,
    Command,
}

impl Category {
    fn label(self) -> &'static str {
        match self {
            Self::Persona => "persona",
            Self::Work => "work",
            Self::Outcome => "outcome",
            Self::Delivery => "delivery",
            Self::Need => "needs you",
            Self::Command => "command",
        }
    }

    fn tone(self, p: theme::Palette) -> Color32 {
        match self {
            Self::Persona => TEAL,
            Self::Work => p.accent,
            Self::Outcome => theme::GREEN,
            Self::Delivery => theme::BLUE,
            Self::Need => p.amber,
            Self::Command => PURPLE,
        }
    }
}

struct Row {
    category: Category,
    persona_id: Option<String>,
    dot: Option<Color32>,
    title: String,
    status: Option<(String, StatusTone)>,
    detail: String,
    pick: Pick,
}

#[derive(Clone, Copy)]
enum CommandKind {
    NewBrief,
    AmendBrief,
    NewConversation,
    NewPersona,
    Find,
    Run,
    FinishRun,
    Pause,
    ResumeAll,
    DockLiveAndChanges,
    DockFlowAndOutputs,
    ToggleFlowStage,
    DockDeltaSequence,
    ToggleDeltaStage,
    DockRawLog,
    Inbox,
    CommandBench,
    Artifacts,
    FileViewer,
    Agreements,
    Responsibilities,
    PersonaProfile,
    Relationships,
    CharacterLab,
    CharacterAtlas,
    Usage,
    Settings,
    Library,
    OperatorDesk,
    ToggleTheme,
}

const COMMANDS: &[(&str, &str, &str, CommandKind)] = &[
    ("New brief…", "brief task work create start", "Start a new work brief", CommandKind::NewBrief),
    ("Amend active brief…", "amend edit update brief revise", "Revise the current brief", CommandKind::AmendBrief),
    ("New conversation…", "social chat talk room", "Open a social room", CommandKind::NewConversation),
    ("New persona…", "add create person character", "Create a new persona", CommandKind::NewPersona),
    ("Search workspace text…", "find grep search text", "Full-text search", CommandKind::Find),
    ("Run workspace", "start follow play go", "Follow live workspace activity", CommandKind::Run),
    ("Finish run", "stop end finish", "Ask active run to settle", CommandKind::FinishRun),
    ("Pause scheduling", "hold pause stop", "Hold global scheduling", CommandKind::Pause),
    ("Wake / Resume personas…", "wake resume stopped continue", "Request fresh decisions", CommandKind::ResumeAll),
    ("Live & Changes dock", "live minds stream changes dock bottom", "Open Live & Changes dock", CommandKind::DockLiveAndChanges),
    ("Flow & Outputs dock", "flow outputs relay terminal command", "Open Flow & Outputs live relay dock", CommandKind::DockFlowAndOutputs),
    ("Expand Flow & Outputs", "expand flow outputs relay stage", "Expand Flow & Outputs visual relay diagram in-place", CommandKind::ToggleFlowStage),
    ("Visual Delta Sequence", "delta diff visual sequence filmstrip changes", "Open Visual Delta Sequence dock", CommandKind::DockDeltaSequence),
    ("Expand Visual Delta Stage", "expand visual delta diff stage canvas compare", "Toggle full visual delta on Stage", CommandKind::ToggleDeltaStage),
    ("Raw Activity Log", "raw activity log timeline events history", "Open Raw Activity Log dock", CommandKind::DockRawLog),
    (
        "Inbox / Needs you",
        "inbox needs you requests replies human messages",
        "Review open requests, messages, and items needing you",
        CommandKind::Inbox,
    ),
    (
        "Command bench",
        "command bench terminal shell run install receipts",
        "Run commands, install tools, and inspect command receipts",
        CommandKind::CommandBench,
    ),
    ("Files & artifacts", "artifacts library assets files", "Browse workspace files", CommandKind::Artifacts),
    ("File viewer…", "open file preview viewer", "Open a file preview", CommandKind::FileViewer),
    ("Agreement book", "agreement consensus terms endorse", "Inspect shared work agreements", CommandKind::Agreements),
    ("Responsibilities", "outcomes commitments handoff duties", "Inspect work outcomes and ownership", CommandKind::Responsibilities),
    (
        "Persona Profile",
        "persona profile identity summary briefs packages files origin",
        "Inspect a persona's profile, briefs, deliveries, and files",
        CommandKind::PersonaProfile,
    ),
    (
        "Relationships / Inter-Persona Flow",
        "relationships inter-persona flow connections correspondence map peers",
        "Inspect inter-persona correspondence, handoffs, and relationship map",
        CommandKind::Relationships,
    ),
    (
        "Character Lab",
        "character lab personality traits voice psychology evaluation",
        "Inspect and shape persona character, traits, and evolution",
        CommandKind::CharacterLab,
    ),
    ("Character Atlas", "map characters atlas", "Explore persona characters", CommandKind::CharacterAtlas),
    (
        "LLM API Tracker & Economics",
        "tokens cost usage spend quota 429 cache cloud gpu credits oauth",
        "Live per-task & global tokens, cache hits, quotas, and hypothetical API/hosting economics",
        CommandKind::Usage,
    ),
    (
        "Settings…",
        "provider model preferences config local llm connection openrouter huggingface",
        "Workspace & model settings",
        CommandKind::Settings,
    ),
    ("Switch workspace…", "library workspace switch open", "Open workspace library", CommandKind::Library),
    ("Operator desk…", "another desk operator window", "Open another operator desk", CommandKind::OperatorDesk),
    ("Toggle theme", "dark light graphite paper appearance", "Switch Graphite / Paper", CommandKind::ToggleTheme),
];

fn command_action(kind: CommandKind) -> Action {
    match kind {
        CommandKind::NewBrief => Action::NewBrief,
        CommandKind::AmendBrief => Action::AmendBrief,
        CommandKind::NewConversation => Action::NewConversation,
        CommandKind::NewPersona => Action::NewPersona,
        CommandKind::Find => Action::Find,
        CommandKind::Run => Action::Run,
        CommandKind::FinishRun => Action::FinishRun,
        CommandKind::Pause => Action::Pause,
        CommandKind::ResumeAll => Action::ResumeAll,
        CommandKind::DockLiveAndChanges => Action::OpenDockMode(DockMode::LiveAndChanges),
        CommandKind::DockFlowAndOutputs => Action::OpenDockMode(DockMode::FlowAndOutputs),
        CommandKind::ToggleFlowStage => Action::ToggleFlowStage,
        CommandKind::DockDeltaSequence => Action::OpenDockMode(DockMode::DeltaSequence),
        CommandKind::ToggleDeltaStage => Action::ToggleDeltaStage,
        CommandKind::DockRawLog => Action::OpenDockMode(DockMode::RawLog),
        CommandKind::Inbox => Action::OpenTool(Tool::Inbox),
        CommandKind::CommandBench => Action::CommandBench,
        CommandKind::Artifacts => Action::OpenTool(Tool::Artifacts),
        CommandKind::FileViewer => Action::FileViewer,
        CommandKind::Agreements => Action::OpenTool(Tool::Agreements),
        CommandKind::Responsibilities => Action::OpenTool(Tool::Responsibilities),
        CommandKind::PersonaProfile => Action::OpenTool(Tool::Profile),
        CommandKind::Relationships => Action::OpenRelationships,
        CommandKind::CharacterLab => Action::OpenTool(Tool::Character),
        CommandKind::CharacterAtlas => Action::OpenTool(Tool::Atlas),
        CommandKind::Usage => Action::OpenTool(Tool::Usage),
        CommandKind::Settings => Action::Settings,
        CommandKind::Library => Action::Library,
        CommandKind::OperatorDesk => Action::OperatorDesk,
        CommandKind::ToggleTheme => Action::ToggleTheme,
    }
}

fn command_available(action: &Action, has_open_work: bool, is_running: bool) -> bool {
    match action {
        Action::AmendBrief | Action::ResumeAll => has_open_work,
        Action::Run => has_open_work && !is_running,
        Action::FinishRun => is_running,
        _ => true,
    }
}

fn contains_ci(haystack: &str, needle_lower: &str) -> bool {
    if needle_lower.is_empty() {
        return true;
    }
    if needle_lower.is_ascii() {
        let n = needle_lower.as_bytes();
        return haystack
            .as_bytes()
            .windows(n.len())
            .any(|w| w.eq_ignore_ascii_case(n));
    }
    haystack.to_lowercase().contains(needle_lower)
}

fn need_title(model: &StageModel, n: &Need) -> String {
    match n.kind {
        NeedKind::Paused => {
            if n.reference == "global" {
                "Resume all scheduling".to_owned()
            } else if n.reference == "admission" {
                "Resume new calls".to_owned()
            } else if let Some(id) = n.persona.as_deref().filter(|id| !id.is_empty()) {
                clip(&format!("Resume {}", model.label(id)), 54)
            } else if let Some(w) = n.work.as_deref().filter(|w| !w.is_empty()) {
                clip(&format!("Resume {}", model.work_title(w)), 54)
            } else {
                let fallback = if n.reference.is_empty() {
                    n.title.trim().to_owned()
                } else {
                    n.reference.replace(':', " ")
                };
                if fallback.is_empty() {
                    "Resume scheduling".to_owned()
                } else {
                    clip(&format!("Resume {fallback}"), 54)
                }
            }
        }
        NeedKind::RejectionLoop { count, .. } => {
            if let Some(id) = n.persona.as_deref().filter(|id| !id.is_empty()) {
                clip(&format!("{} · {} rejected", model.label(id), count), 54)
            } else {
                clip(&n.title, 54)
            }
        }
        NeedKind::Request | NeedKind::Review => clip(&n.title, 54),
    }
}

fn build_results(view: &View, query: &str) -> (Vec<Row>, usize) {
    let model = view.model;
    let query_lower = query.trim().to_lowercase();
    let tokens: Vec<&str> = query_lower.split_whitespace().collect();
    let empty_query = tokens.is_empty();
    let matches_query = |fields: &[&str]| -> bool {
        empty_query
            || tokens
                .iter()
                .all(|tok| fields.iter().any(|f| contains_ci(f, tok)))
    };

    let has_open_work = model.works.iter().any(|w| w.is_open());
    let is_running = model.pulse.runner;
    let available_commands = COMMANDS
        .iter()
        .filter(|&&(_, _, _, kind)| {
            command_available(&command_action(kind), has_open_work, is_running)
        })
        .count();

    let mut total_matches = if empty_query {
        model.urgent_needs().count()
            + model.personas.len()
            + model.works.len()
            + model.deliveries.len()
            + model.outcomes.len()
            + available_commands
    } else {
        0
    };
    let mut rows: Vec<Row> = Vec::with_capacity(if empty_query {
        total_matches.min(MAX_RESULTS)
    } else {
        MAX_RESULTS.min(16)
    });

    // 1. Urgent Needs (unfiltered quota: up to 8): friendly paused labels and operator blockers.
    if !empty_query || rows.len() < MAX_RESULTS {
        let mut added = 0usize;
        for n in model.urgent_needs() {
            if empty_query && (added >= UNFILTERED_NEEDS_QUOTA || rows.len() >= MAX_RESULTS) {
                break;
            }
            let persona_id = n
                .persona
                .as_deref()
                .filter(|id| !id.is_empty() && model.persona(id).is_some());
            let work_id = n
                .work
                .as_deref()
                .filter(|id| !id.is_empty() && model.work(id).is_some());
            let who = persona_id.map(|id| model.label(id));
            let kind_label = match n.kind {
                NeedKind::Request => "request",
                NeedKind::Paused => "paused",
                NeedKind::RejectionLoop { .. } => "rejected",
                NeedKind::Review => "review",
            };
            let title = need_title(model, n);
            if matches_query(&[
                &title,
                &n.title,
                &n.detail,
                &n.reference,
                who.unwrap_or(""),
                kind_label,
                "needs",
                "urgent",
            ]) {
                if !empty_query {
                    total_matches += 1;
                }
                if rows.len() < MAX_RESULTS {
                    let status_tone = match n.kind {
                        NeedKind::Request => StatusTone::Amber,
                        NeedKind::Paused | NeedKind::RejectionLoop { .. } => StatusTone::Coral,
                        NeedKind::Review => StatusTone::Teal,
                    };
                    let detail = if matches!(n.kind, NeedKind::Paused | NeedKind::RejectionLoop { .. }) {
                        if n.detail.is_empty() {
                            String::new()
                        } else {
                            clip(&n.detail, 48)
                        }
                    } else {
                        match (who, n.detail.is_empty()) {
                            (Some(who), false) => format!("{who} · {}", clip(&n.detail, 40)),
                            (Some(who), true) => who.to_owned(),
                            (None, false) => clip(&n.detail, 48),
                            (None, true) => String::new(),
                        }
                    };
                    let pick = match n.kind {
                        NeedKind::Request => Pick::Focus(Focus::Request(n.reference.clone())),
                        NeedKind::Review => Pick::Focus(Focus::Delivery(n.reference.clone())),
                        NeedKind::RejectionLoop { seq, .. } => match (persona_id, seq) {
                            (Some(pid), Some(rej_seq)) => Pick::FocusAndAct(
                                Focus::Persona(pid.to_owned()),
                                Action::OpenRejection(rej_seq),
                            ),
                            (Some(pid), None) => Pick::Focus(Focus::Persona(pid.to_owned())),
                            (None, Some(rej_seq)) => Pick::Act(Action::OpenRejection(rej_seq)),
                            (None, None) => Pick::Focus(Focus::None),
                        },
                        NeedKind::Paused => {
                            let enable = Action::Enable(n.reference.clone());
                            if let Some(pid) = persona_id {
                                Pick::FocusAndAct(Focus::Persona(pid.to_owned()), enable)
                            } else if let Some(wid) = work_id {
                                Pick::FocusAndAct(Focus::Work(wid.to_owned()), enable)
                            } else {
                                Pick::Act(enable)
                            }
                        }
                    };
                    rows.push(Row {
                        category: Category::Need,
                        persona_id: None,
                        dot: persona_id.map(|id| view.color(id)),
                        title,
                        status: Some((kind_label.to_owned(), status_tone)),
                        detail,
                        pick,
                    });
                    added += 1;
                }
            }
        }
    }

    // 2. Personas (unfiltered quota: up to 12): colored dot + name + live state + clipped doing.
    if !empty_query || rows.len() < MAX_RESULTS {
        let mut added = 0usize;
        for person in &model.personas {
            if empty_query && (added >= UNFILTERED_PERSONAS_QUOTA || rows.len() >= MAX_RESULTS) {
                break;
            }
            let state_label = person.state.label();
            if matches_query(&[
                &person.label,
                &person.id,
                state_label,
                &person.doing,
                "persona",
            ]) {
                if !empty_query {
                    total_matches += 1;
                }
                if rows.len() < MAX_RESULTS {
                    rows.push(Row {
                        category: Category::Persona,
                        persona_id: Some(person.id.clone()),
                        dot: Some(view.color(&person.id)),
                        title: clip(&person.label, 32),
                        status: Some((state_label.to_owned(), StatusTone::State(person.state))),
                        detail: clip(&person.doing, 56),
                        pick: Pick::Focus(Focus::Persona(person.id.clone())),
                    });
                    added += 1;
                }
            }
        }
    }

    // 3. Works (unfiltered quota: up to 6): title + member/delivery counts.
    if !empty_query || rows.len() < MAX_RESULTS {
        let mut added = 0usize;
        for w in &model.works {
            if empty_query && (added >= UNFILTERED_WORKS_QUOTA || rows.len() >= MAX_RESULTS) {
                break;
            }
            if matches_query(&[&w.title, &w.need, &w.id, &w.phase, "work", "brief"]) {
                if !empty_query {
                    total_matches += 1;
                }
                if rows.len() < MAX_RESULTS {
                    let people_word = if w.members.len() == 1 {
                        "persona"
                    } else {
                        "personas"
                    };
                    let deliv_word = if w.deliveries.len() == 1 {
                        "delivery"
                    } else {
                        "deliveries"
                    };
                    let mut detail = format!(
                        "{} {people_word} · {} {deliv_word}",
                        w.members.len(),
                        w.deliveries.len()
                    );
                    if !w.outcomes.is_empty() {
                        let out_word = if w.outcomes.len() == 1 {
                            "outcome"
                        } else {
                            "outcomes"
                        };
                        detail.push_str(&format!(" · {} {out_word}", w.outcomes.len()));
                    }
                    let status = (!w.is_open()).then(|| (w.phase.replace('_', " "), StatusTone::Muted));
                    rows.push(Row {
                        category: Category::Work,
                        persona_id: None,
                        dot: None,
                        title: clip(&w.title, 54),
                        status,
                        detail,
                        pick: Pick::Focus(Focus::Work(w.id.clone())),
                    });
                    added += 1;
                }
            }
        }
    }

    // 4. Deliveries (unfiltered quota: up to 10): title + owner + check status.
    if !empty_query || rows.len() < MAX_RESULTS {
        let mut added = 0usize;
        for d in &model.deliveries {
            if empty_query && (added >= UNFILTERED_DELIVERIES_QUOTA || rows.len() >= MAX_RESULTS) {
                break;
            }
            let owner_id = (!d.owner.is_empty()).then_some(d.owner.as_str());
            let owner_label = owner_id.map_or("Unknown", |id| model.label(id));
            let (status_text, status_tone): (Cow<'static, str>, StatusTone) =
                if d.checks_failed > 0 {
                    (Cow::Owned(format!("{} failed", d.checks_failed)), StatusTone::Coral)
                } else {
                    match d.accepted {
                        Some(true) => (Cow::Borrowed("accepted"), StatusTone::Green),
                        Some(false) => (Cow::Borrowed("returned"), StatusTone::Coral),
                        None if d.checks > 0 => {
                            let check_word = if d.checks == 1 { "check" } else { "checks" };
                            (
                                Cow::Owned(format!("{} {check_word} ok", d.checks)),
                                StatusTone::Green,
                            )
                        }
                        None if d.reviewed => (Cow::Borrowed("reviewed"), StatusTone::Muted),
                        None => (Cow::Borrowed("unreviewed"), StatusTone::Amber),
                    }
                };
            if matches_query(&[
                &d.title,
                owner_label,
                &d.scope,
                &d.reference,
                status_text.as_ref(),
                "delivery",
            ]) {
                if !empty_query {
                    total_matches += 1;
                }
                if rows.len() < MAX_RESULTS {
                    let check_summary = if d.checks_failed > 0 {
                        let total_checks = d.checks.max(d.checks_failed);
                        let check_word = if total_checks == 1 { "check" } else { "checks" };
                        format!("{}/{total_checks} {check_word} failed", d.checks_failed)
                    } else if d.checks > 0 {
                        let check_word = if d.checks == 1 { "check" } else { "checks" };
                        format!("{} {check_word} passed", d.checks)
                    } else if d.scope == "claimed_complete" {
                        "complete".to_owned()
                    } else {
                        d.scope.replace('_', " ")
                    };
                    let detail = if check_summary.is_empty() {
                        owner_label.to_owned()
                    } else {
                        format!("{owner_label} · {check_summary}")
                    };
                    rows.push(Row {
                        category: Category::Delivery,
                        persona_id: None,
                        dot: owner_id.map(|id| view.color(id)),
                        title: clip(&d.title, 50),
                        status: Some((status_text.into_owned(), status_tone)),
                        detail,
                        pick: Pick::Focus(Focus::Delivery(d.reference.clone())),
                    });
                    added += 1;
                }
            }
        }
    }

    // 5. Outcomes (unfiltered quota: up to 8): short title + owner + state.
    if !empty_query || rows.len() < MAX_RESULTS {
        let mut added = 0usize;
        for o in &model.outcomes {
            if empty_query && (added >= UNFILTERED_OUTCOMES_QUOTA || rows.len() >= MAX_RESULTS) {
                break;
            }
            let owner_id = (!o.owner.is_empty()).then_some(o.owner.as_str());
            let owner_label = owner_id.map_or("Unowned", |id| model.label(id));
            let state_raw = if outcome_is_withdrawn(o) {
                "withdrawn"
            } else if o.state.is_empty() {
                o.ownership_state.as_str()
            } else {
                o.state.as_str()
            };
            if matches_query(&[
                &o.short_title,
                &o.description,
                owner_label,
                state_raw,
                "outcome",
            ]) {
                if !empty_query {
                    total_matches += 1;
                }
                if rows.len() < MAX_RESULTS {
                    let title_src = if o.short_title.trim().is_empty() {
                        o.description.as_str()
                    } else {
                        o.short_title.as_str()
                    };
                    let state_label = match state_raw {
                        "claimed_complete" => "complete".to_owned(),
                        other => other.replace('_', " "),
                    };
                    let state_tone = match state_raw {
                        "withdrawn" => StatusTone::Muted,
                        "claimed_complete" | "complete" | "done" | "accepted" => StatusTone::Green,
                        "ready_owner" | "in_progress" | "active" => StatusTone::Teal,
                        "waiting_owner" | "waiting" => StatusTone::Amber,
                        "unowned" | "gap" | "blocked" => StatusTone::Coral,
                        _ => StatusTone::Muted,
                    };
                    let detail = if !o.work.is_empty() && model.works.len() > 1 {
                        format!("{owner_label} · {}", clip(model.work_title(&o.work), 24))
                    } else {
                        owner_label.to_owned()
                    };
                    rows.push(Row {
                        category: Category::Outcome,
                        persona_id: None,
                        dot: owner_id.map(|id| view.color(id)),
                        title: clip(title_src, 52),
                        status: (!state_label.is_empty()).then_some((state_label, state_tone)),
                        detail,
                        pick: Pick::Focus(Focus::Outcome(o.reference.clone())),
                    });
                    added += 1;
                }
            }
        }
    }

    // 6. Commands (available commands included in unfiltered overview inside MAX_RESULTS).
    if !empty_query || rows.len() < MAX_RESULTS {
        for &(label, keys, desc, kind) in COMMANDS {
            let action = command_action(kind);
            if !command_available(&action, has_open_work, is_running) {
                continue;
            }
            if empty_query && rows.len() >= MAX_RESULTS {
                break;
            }
            if matches_query(&[label, keys, desc, "command"]) {
                if !empty_query {
                    total_matches += 1;
                }
                if rows.len() < MAX_RESULTS {
                    rows.push(Row {
                        category: Category::Command,
                        persona_id: None,
                        dot: None,
                        title: label.to_owned(),
                        status: None,
                        detail: desc.to_owned(),
                        pick: Pick::Act(action),
                    });
                }
            }
        }
    }

    (rows, total_matches)
}

/// Paint the palette overlay when open. Returns `true` when the operator
/// picked a focus jump (so any open deep-tool sheet can close to reveal Stage).
pub(super) fn show(
    ctx: &egui::Context,
    view: &View,
    state: &mut State,
    focus: &mut Focus,
    actions: &mut Actions,
) -> bool {
    let input_id = egui::Id::new(INPUT);
    if !state.open {
        if ctx.memory(|m| m.has_focus(input_id)) {
            ctx.memory_mut(|m| m.surrender_focus(input_id));
        }
        return false;
    }

    let find_shortcut = egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, egui::Key::F);
    let (enter, up, down, escape, switch_find_shortcut) = ctx.input_mut(|i| {
        (
            i.consume_key(egui::Modifiers::NONE, egui::Key::Enter),
            i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp),
            i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown),
            i.consume_key(egui::Modifiers::NONE, egui::Key::Escape),
            i.consume_shortcut(&find_shortcut),
        )
    });
    if escape {
        state.open = false;
        ctx.memory_mut(|m| m.surrender_focus(input_id));
        ctx.request_repaint();
        return false;
    }
    let mut switch_to_find = switch_find_shortcut;

    let dark = ctx.style().visuals.dark_mode;
    let p = theme::Palette::new(dark);

    state.ensure_cache(view);
    let row_count = state.cache.as_ref().map_or(0, |c| c.rows.len());

    let moved = up || down;
    let pointer_moved = ctx.input(|i| i.pointer.delta().length_sq() > 0.25_f32);
    if down && row_count > 0 {
        state.cursor = (state.cursor + 1).min(row_count - 1);
    }
    if up {
        state.cursor = state.cursor.saturating_sub(1);
    }
    state.cursor = state.cursor.min(row_count.saturating_sub(1));
    let mut chosen: Option<usize> = enter.then_some(state.cursor).filter(|_| row_count > 0);
    let mut hovered_cursor: Option<usize> = None;
    let mut close_clicked = false;

    let screen = ctx.content_rect();
    let tight = screen.width() < 420.0_f32 || screen.height() < 340.0_f32;
    let margin: i8 = if tight { 8 } else { 14 };
    let modal = egui::Modal::new(egui::Id::new("stage-palette"))
        .area(
            egui::Modal::default_area(egui::Id::new("stage-palette-area")).anchor(
                egui::Align2::CENTER_TOP,
                egui::vec2(
                    0.0_f32,
                    if tight {
                        6.0_f32
                    } else {
                        (screen.height() * 0.09_f32).clamp(10.0_f32, 84.0_f32)
                    },
                ),
            ),
        )
        .frame(
            egui::Frame::popup(&ctx.style())
                .fill(p.panel)
                .stroke(Stroke::new(1.0_f32, p.border))
                .corner_radius(CornerRadius::same(10))
                .inner_margin(egui::Margin::same(margin))
                .shadow(p.elevated_shadow()),
        )
        .backdrop_color(p.backdrop_scrim())
        .show(ctx, |ui| {
            let modal_w = (screen.width() - 2.0_f32 * f32::from(margin) - 16.0_f32)
                .clamp(240.0_f32, 650.0_f32);
            ui.set_width(modal_w);
            ui.spacing_mut().item_spacing.y = if tight { 5.0_f32 } else { 7.0_f32 };

            // Precision Studio Palette Header (visual twin of workspace_find)
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 7.0_f32;
                let (emblem_rect, _) =
                    ui.allocate_exact_size(egui::vec2(22.0_f32, 22.0_f32), egui::Sense::hover());
                ui.painter()
                    .rect_filled(emblem_rect, CornerRadius::same(5), p.plinth);
                ui.painter().rect_stroke(
                    emblem_rect,
                    CornerRadius::same(5),
                    Stroke::new(0.85_f32, p.border_for(p.accent)),
                    StrokeKind::Inside,
                );
                // Crisp vector compass-chevron emblem
                let ec = emblem_rect.center();
                let r = 4.6_f32;
                let diamond = vec![
                    Pos2::new(ec.x, ec.y - r),
                    Pos2::new(ec.x + r, ec.y),
                    Pos2::new(ec.x, ec.y + r),
                    Pos2::new(ec.x - r, ec.y),
                ];
                ui.painter()
                    .add(Shape::closed_line(diamond, Stroke::new(1.25_f32, p.accent)));
                ui.painter().circle_filled(ec, 1.35_f32, p.accent);

                if tight {
                    ui.label(
                        RichText::new("Commands")
                            .strong()
                            .size(15.0_f32)
                            .color(p.text),
                    );
                } else {
                    ui.label(design::safe_display("Command & Jump", 23.0_f32, p.text));
                }

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 6.0_f32;
                    let esc_btn = egui::Button::new(
                        RichText::new("Esc")
                            .monospace()
                            .size(10.5_f32)
                            .color(p.muted),
                    )
                    .fill(p.field)
                    .stroke(Stroke::new(0.75_f32, p.border))
                    .corner_radius(CornerRadius::same(4))
                    .small();
                    if ui
                        .add(esc_btn)
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text("Close command palette (Esc)")
                        .clicked()
                    {
                        close_clicked = true;
                    }
                    if !tight {
                        let find_key = if cfg!(target_os = "macos") {
                            "⌘F"
                        } else {
                            "Ctrl+F"
                        };
                        let find_btn = egui::Button::new(
                            RichText::new(format!("{find_key} Find"))
                                .size(11.0_f32)
                                .color(p.muted),
                        )
                        .fill(p.field)
                        .stroke(Stroke::new(0.75_f32, p.hairline))
                        .corner_radius(CornerRadius::same(4))
                        .small();
                        if ui
                            .add(find_btn)
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .on_hover_text(format!("Switch to Find in workspace ({find_key})"))
                            .clicked()
                        {
                            switch_to_find = true;
                        }
                    }
                });
            });

            // Framed Precision Search Plate
            let mut query_changed = false;
            let input_has_focus = ctx.memory(|m| m.has_focus(input_id));
            let has_query = !state.query.is_empty();
            egui::Frame::new()
                .fill(p.field)
                .stroke(Stroke::new(
                    if input_has_focus { 1.25_f32 } else { 0.85_f32 },
                    if input_has_focus { p.accent } else { p.border },
                ))
                .corner_radius(CornerRadius::same(7))
                .inner_margin(egui::Margin::symmetric(9, 5))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 7.0_f32;
                        let (icon_r, _) = ui.allocate_exact_size(
                            egui::vec2(14.0_f32, 14.0_f32),
                            egui::Sense::hover(),
                        );
                        theme::paint_icon(
                            ui.painter(),
                            icon_r,
                            theme::Icon::Search,
                            if input_has_focus { p.accent } else { p.muted },
                        );
                        let clear_reserve = if has_query { 24.0_f32 } else { 0.0_f32 };
                        let input_w = (ui.available_width() - clear_reserve).max(80.0_f32);
                        let input = ui.add(
                            egui::TextEdit::singleline(&mut state.query)
                                .id(input_id)
                                .frame(false)
                                .font(FontId::proportional(14.0_f32))
                                .hint_text(
                                    "Jump to persona, work, outcome, delivery — or run a command…",
                                )
                                .desired_width(input_w),
                        );
                        if input.changed() {
                            query_changed = true;
                        }
                        if chosen.is_none() && !close_clicked && !switch_to_find {
                            input.request_focus();
                        }
                        if has_query
                            && ui
                                .add(
                                    egui::Button::new(
                                        RichText::new("×")
                                            .monospace()
                                            .size(13.0_f32)
                                            .color(p.muted),
                                    )
                                    .frame(false),
                                )
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .on_hover_text("Clear search")
                                .clicked()
                        {
                            state.query.clear();
                            query_changed = true;
                        }
                    });
                });
            if query_changed {
                state.cursor = 0;
                state.ensure_cache(view);
                let updated_len = state.cache.as_ref().map_or(0, |c| c.rows.len());
                chosen = enter.then_some(state.cursor).filter(|_| updated_len > 0);
            }

            let (rows, total_matches): (&[Row], usize) = match state.cache.as_ref() {
                Some(c) => (c.rows.as_slice(), c.total_matches),
                None => (&[], 0),
            };

            egui::ScrollArea::vertical()
                .id_salt("stage-palette-rows")
                .max_height(380.0_f32.min((screen.height() - 210.0_f32).max(140.0_f32)))
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 2.0_f32;
                    ui.style_mut().interaction.selectable_labels = false;
                    let mut prev_category: Option<Category> = None;
                    for (i, row) in rows.iter().enumerate() {
                        if prev_category.is_some_and(|prev| prev != row.category) {
                            let (sep_rect, _) = ui.allocate_exact_size(
                                egui::vec2(ui.available_width(), 7.0_f32),
                                egui::Sense::hover(),
                            );
                            ui.painter().line_segment(
                                [
                                    Pos2::new(sep_rect.left() + 6.0_f32, sep_rect.center().y),
                                    Pos2::new(sep_rect.right() - 6.0_f32, sep_rect.center().y),
                                ],
                                Stroke::new(0.75_f32, p.hairline.gamma_multiply(0.85_f32)),
                            );
                        }
                        prev_category = Some(row.category);
                        let selected = i == state.cursor;
                        let resp = paint_row(ui, view, row, selected, p, dark);
                        if selected && moved {
                            resp.scroll_to_me(None);
                        }
                        if !moved && pointer_moved && resp.hovered() {
                            hovered_cursor = Some(i);
                        }
                        if resp.clicked() {
                            chosen = Some(i);
                        }
                    }
                    if rows.is_empty() {
                        ui.add_space(10.0_f32);
                        ui.horizontal(|ui| {
                            ui.add_space(6.0_f32);
                            ui.label(
                                RichText::new(
                                    "No matching personas, works, outcomes, deliveries, or commands.",
                                )
                                .size(12.5_f32)
                                .color(p.muted),
                            );
                        });
                        ui.add_space(10.0_f32);
                    }
                });

            let (foot_line, _) = ui.allocate_exact_size(
                egui::vec2(ui.available_width(), 1.0_f32),
                egui::Sense::hover(),
            );
            ui.painter().line_segment(
                [
                    Pos2::new(foot_line.left(), foot_line.center().y),
                    Pos2::new(foot_line.right(), foot_line.center().y),
                ],
                Stroke::new(0.75_f32, p.hairline),
            );
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 5.0_f32;
                design::paint_keycap(ui, "↑↓", p);
                ui.label(RichText::new("navigate").size(10.5_f32).color(p.muted));
                ui.add_space(4.0_f32);
                design::paint_keycap(ui, "↵", p);
                ui.label(RichText::new("select").size(10.5_f32).color(p.muted));
                if modal_w >= 360.0_f32 {
                    ui.add_space(4.0_f32);
                    design::paint_keycap(ui, "Esc", p);
                    ui.label(RichText::new("close").size(10.5_f32).color(p.muted));
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let count_str = if total_matches > rows.len() {
                        format!("showing {} of {}", rows.len(), total_matches)
                    } else if total_matches == 1 {
                        "1 result".to_owned()
                    } else {
                        format!("{total_matches} results")
                    };
                    ui.label(
                        RichText::new(count_str)
                            .monospace()
                            .size(10.0_f32)
                            .color(p.muted),
                    );
                });
            });
        });

    let modal_painter = ctx.layer_painter(modal.response.layer_id);
    design::specimen_card_chrome(
        &modal_painter,
        modal.response.rect,
        10.0_f32,
        Some(p.accent),
        p,
        dark,
    );

    if let Some(idx) = hovered_cursor {
        if state.cursor != idx {
            state.cursor = idx;
            ctx.request_repaint();
        }
    }

    let mut should_close =
        close_clicked || modal.backdrop_response.clicked() || modal.should_close();
    let mut picked_focus = false;
    if switch_to_find {
        actions.push(Action::Find);
        should_close = true;
    } else {
        let picked = chosen
            .and_then(|i| state.cache.as_ref().and_then(|c| c.rows.get(i)))
            .map(|row| row.pick.clone());
        if let Some(pick) = picked {
            match pick {
                Pick::Focus(f) => {
                    *focus = f;
                    picked_focus = true;
                }
                Pick::Act(a) => actions.push(a),
                Pick::FocusAndAct(f, a) => {
                    *focus = f;
                    actions.push(a);
                    picked_focus = true;
                }
            }
            should_close = true;
        }
    }
    if should_close {
        state.open = false;
        ctx.memory_mut(|m| m.surrender_focus(input_id));
        ctx.request_repaint();
    }
    picked_focus
}

fn paint_row(
    ui: &mut egui::Ui,
    view: &View,
    row: &Row,
    selected: bool,
    p: theme::Palette,
    dark: bool,
) -> egui::Response {
    let bg_slot = ui.painter().add(Shape::Noop);
    let base_bg = if selected { p.selection } else { p.panel };
    let resp = ui
        .horizontal(|ui| {
            ui.set_width(ui.available_width());
            ui.set_min_height(28.0_f32);
            ui.spacing_mut().item_spacing.x = 7.0_f32;
            ui.add_space(6.0_f32);

            // Fixed-width category pill column for clean vertical alignment.
            category_pill(ui, row.category, base_bg, p, dark);

            // 18px micro persona_sigil on persona rows, or colored dot for linked owners.
            if let Some(pid) = row.persona_id.as_deref() {
                let (sig_rect, _) =
                    ui.allocate_exact_size(egui::Vec2::splat(18.0_f32), egui::Sense::hover());
                view.paint_sigil(ui, sig_rect, pid);
            } else if let Some(dot_color) = row.dot {
                let (dot_rect, _) =
                    ui.allocate_exact_size(egui::vec2(7.0_f32, 7.0_f32), egui::Sense::hover());
                ui.painter().circle_filled(
                    dot_rect.center(),
                    3.5_f32,
                    p.ink_on(dot_color, base_bg),
                );
            }

            // Primary title with responsive max width so status badge & detail never clip.
            let mut title = RichText::new(&row.title).size(13.0_f32).color(p.text);
            if selected {
                title = title.strong();
            }
            let status_reserve = row.status.as_ref().map_or(0.0_f32, |(status_label, _)| {
                egui::WidgetText::from(
                    RichText::new(status_label).size(10.5_f32).strong(),
                )
                .into_galley(
                    ui,
                    Some(egui::TextWrapMode::Extend),
                    f32::INFINITY,
                    egui::TextStyle::Small,
                )
                .size()
                .x
                .ceil()
                    + 20.0_f32
            });
            let remaining = ui.available_width().max(80.0_f32);
            let detail_reserve = if row.detail.is_empty() {
                0.0_f32
            } else {
                (remaining * 0.32_f32).clamp(72.0_f32, 185.0_f32)
            };
            let title_max_w = (remaining - status_reserve - detail_reserve - 8.0_f32).max(96.0_f32);
            let natural_title_w = egui::WidgetText::from(title.clone())
                .into_galley(
                    ui,
                    Some(egui::TextWrapMode::Extend),
                    f32::INFINITY,
                    egui::TextStyle::Body,
                )
                .size()
                .x
                .ceil()
                + 2.0_f32;
            let title_w = natural_title_w.min(title_max_w);
            ui.add_sized(
                [title_w, 18.0_f32],
                egui::Label::new(title)
                    .truncate()
                    .selectable(false)
                    .halign(egui::Align::Min),
            );

            // Optional live state / check status badge.
            if let Some((status_label, tone)) = &row.status {
                let status_tone = tone.color(p);
                let st_fill = base_bg.lerp_to_gamma(
                    status_tone,
                    if dark { 0.18_f32 } else { 0.12_f32 },
                );
                let st_ink = p.ink_on(status_tone, st_fill);
                egui::Frame::new()
                    .fill(st_fill)
                    .stroke(Stroke::new(0.65_f32, st_ink.gamma_multiply(0.35_f32)))
                    .corner_radius(CornerRadius::same(4))
                    .inner_margin(egui::Margin::symmetric(5, 1))
                    .show(ui, |ui| {
                        ui.add(
                            egui::Label::new(
                                RichText::new(status_label)
                                    .size(10.5_f32)
                                    .strong()
                                    .color(st_ink),
                            )
                            .wrap_mode(egui::TextWrapMode::Extend)
                            .selectable(false),
                        );
                    });
            }

            // Clipped secondary preview / metadata.
            if !row.detail.is_empty() {
                let detail_ink = p.ink_on(p.muted, base_bg);
                ui.add(
                    egui::Label::new(RichText::new(&row.detail).size(11.5_f32).color(detail_ink))
                        .truncate()
                        .selectable(false),
                );
            }
        })
        .response
        .interact(egui::Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);

    if selected {
        let bar = Rect::from_min_max(
            Pos2::new(resp.rect.left(), resp.rect.top() + 3.0_f32),
            Pos2::new(resp.rect.left() + 2.5_f32, resp.rect.bottom() - 3.0_f32),
        );
        ui.painter().set(
            bg_slot,
            Shape::Vec(vec![
                egui::epaint::RectShape::filled(resp.rect, CornerRadius::same(5), p.selection)
                    .into(),
                egui::epaint::RectShape::stroke(
                    resp.rect,
                    CornerRadius::same(5),
                    Stroke::new(0.75_f32, p.accent.gamma_multiply(0.55_f32)),
                    StrokeKind::Inside,
                )
                .into(),
                egui::epaint::RectShape::filled(
                    bar,
                    CornerRadius::same(1),
                    p.ink_on(p.accent, p.selection),
                )
                .into(),
            ]),
        );
    } else if resp.hovered() {
        ui.painter().set(
            bg_slot,
            egui::epaint::RectShape::filled(resp.rect, CornerRadius::same(5), p.hover),
        );
    }

    resp
}

fn category_pill(
    ui: &mut egui::Ui,
    category: Category,
    row_bg: Color32,
    p: theme::Palette,
    dark: bool,
) {
    let tone = category.tone(p);
    let fill = row_bg.lerp_to_gamma(tone, if dark { 0.20_f32 } else { 0.13_f32 });
    let ink = p.ink_on(tone, fill);
    ui.allocate_ui_with_layout(
        egui::vec2(72.0_f32, 18.0_f32),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            egui::Frame::new()
                .fill(fill)
                .stroke(Stroke::new(0.65_f32, ink.gamma_multiply(0.35_f32)))
                .corner_radius(CornerRadius::same(4))
                .inner_margin(egui::Margin::symmetric(5, 1))
                .show(ui, |ui| {
                    ui.add(
                        egui::Label::new(
                            RichText::new(category.label())
                                .monospace()
                                .size(9.5_f32)
                                .strong()
                                .color(ink),
                        )
                        .wrap_mode(egui::TextWrapMode::Extend)
                        .selectable(false),
                    );
                });
        },
    );
}
