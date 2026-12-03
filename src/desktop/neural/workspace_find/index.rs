use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Person,
    TaskRole,
    Activity,
    Event,
    Request,
    Delivery,
    File,
}

impl Kind {
    // Events are an exact lookup, not another catalogue to list or scan.
    pub const FILTERS: [Self; 6] = [
        Self::Person,
        Self::Activity,
        Self::TaskRole,
        Self::Request,
        Self::Delivery,
        Self::File,
    ];

    pub fn filter(self) -> &'static str {
        match self {
            Self::Person => "Personas",
            Self::TaskRole => "Task roles",
            Self::Activity => "Activities",
            Self::Event => "Event",
            Self::Request => "Requests",
            Self::Delivery => "Deliveries",
            Self::File => "Files",
        }
    }

    pub fn short_badge(self) -> &'static str {
        match self {
            Self::Person => "PERSONA",
            Self::TaskRole => "ROLE",
            Self::Activity => "ACTIVITY",
            Self::Event => "EVENT",
            Self::Request => "REQUEST",
            Self::Delivery => "DELIVERY",
            Self::File => "FILE",
        }
    }

    pub fn icon(self) -> Icon {
        match self {
            Self::Person | Self::TaskRole => Icon::People,
            Self::Activity | Self::Event => Icon::Activity,
            Self::Request => Icon::Questions,
            Self::Delivery => Icon::Folder,
            Self::File => Icon::Files,
        }
    }

    pub fn accent(self) -> Color32 {
        match self {
            Self::Person => theme::ACCENT,
            Self::TaskRole => Color32::from_rgb(232, 178, 94),
            Self::Activity => theme::BLUE,
            Self::Event => PURPLE,
            Self::Request => Color32::from_rgb(237, 133, 130),
            Self::Delivery => theme::GREEN,
            Self::File => TEAL,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum MatchReason {
    Filename,
    Title,
    Reference,
    Member,
    Cue,
    Activity,
    Detail,
}

impl MatchReason {
    pub fn label(self) -> &'static str {
        match self {
            Self::Filename => "FILENAME",
            Self::Title => "TITLE",
            Self::Reference => "REF",
            Self::Member => "MEMBER",
            Self::Cue => "CUE",
            Self::Activity => "BRIEF",
            Self::Detail => "DETAIL",
        }
    }

    pub fn accent(self) -> Color32 {
        match self {
            Self::Filename => TEAL,
            Self::Title => theme::ACCENT,
            Self::Reference => PURPLE,
            Self::Member => theme::GREEN,
            Self::Cue => Color32::from_rgb(232, 178, 94),
            Self::Activity => theme::BLUE,
            Self::Detail => Color32::from_rgb(160, 166, 172),
        }
    }
}

pub(super) struct Entry {
    pub kind: Kind,
    pub reference: String,
    pub work: String,
    pub title: String,
    pub subtitle: String,
    pub actor: String,
    pub badge: String,
    pub members: Vec<String>,
    title_folded: String,
    subtitle_folded: String,
    reference_folded: String,
    members_folded: String,
    cues_folded: String,
    search: String,
}

impl Entry {
    #[allow(clippy::too_many_arguments)]
    fn new(
        kind: Kind,
        reference: &str,
        work: &str,
        title: &str,
        subtitle: String,
        actor: &str,
        badge: String,
        members: Vec<String>,
        members_extra: &str,
        cues_extra: &str,
    ) -> Self {
        let title_folded = title.to_lowercase();
        let subtitle_folded = subtitle.to_lowercase();
        let reference_folded = reference.to_lowercase();
        let members_folded = members_extra.to_lowercase();
        let cues_folded = cues_extra.to_lowercase();
        let search = format!(
            "{}\n{title_folded}\n{subtitle_folded}\n{reference_folded}\n{work}\n{actor}\n{badge}\n{members_folded}\n{cues_folded}",
            kind.filter()
        )
        .to_lowercase();
        Self {
            kind,
            reference: reference.into(),
            work: work.into(),
            title: title.into(),
            subtitle,
            actor: actor.into(),
            badge,
            members,
            title_folded,
            subtitle_folded,
            reference_folded,
            members_folded,
            cues_folded,
            search,
        }
    }
}

struct EarlierFile {
    path: String,
    work: String,
    recorded_by: String,
}

#[derive(Default)]
pub(super) struct Index {
    pub generation: Option<u64>,
    pub entries: Vec<Entry>,
    activity_titles: BTreeMap<String, String>,
    events_seen: usize,
    earlier: BTreeMap<String, EarlierFile>,
}

impl Index {
    pub fn refresh(&mut self, app: &App) {
        self.generation = Some(app.home_index.generation);
        self.activity_titles = app
            .home_index
            .activities
            .iter()
            .map(|a| (a.id.clone(), a.title.to_lowercase()))
            .collect();
        // Only committed and resolved file operations receive this projection.
        // Read each one once even if live calls keep refreshing the workspace.
        for e in &app.events[self.events_seen..] {
            let outcome = &e["tool_outcome"];
            if let (Some(reference), Some(path)) = (
                outcome["file_reference"].as_str(),
                outcome["file_path"].as_str(),
            ) {
                if !path.is_empty() && reference.starts_with("asset:") {
                    self.earlier
                        .entry(reference.into())
                        .or_insert_with(|| EarlierFile {
                            path: path.into(),
                            work: s(e, "work").into(),
                            recorded_by: s(e, "actor").into(),
                        });
                }
            }
        }
        self.events_seen = app.events.len();
        let files: BTreeMap<_, _> = app
            .snapshot
            .assets
            .iter()
            .map(|a| (s(a, "reference"), s(&a["body"], "path")))
            .collect();
        let file_names = |body: &Value| {
            body["artifacts"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(|r| files.get(r).copied().unwrap_or(r))
                .collect::<Vec<_>>()
                .join("\n")
        };
        self.entries.clear();
        let rows = &mut self.entries;
        let requests = app.records("human_requests");
        let mut request_rows = requests
            .iter()
            .map(|r| {
                let body = &r["body"];
                let requester = s(body, "requester");
                let author = app.label(requester);
                let state = s(body, "state");
                let phase_label = inbox::phase(state).0;
                let subtitle = format!("Human request  ·  {phase_label}  ·  From {author}");
                let subtitle = match (state, body["claimed_by"].as_str()) {
                    ("in_progress", Some(holder)) => format!("{subtitle}  ·  Held by {holder}"),
                    _ => subtitle,
                };
                let member_files = file_names(body);
                let cues = format!(
                    "{}\n{}\n{}",
                    s(body, "action"),
                    s(body, "return_requested"),
                    s(&body["field_packet"], "instructions"),
                );
                let entry = Entry::new(
                    Kind::Request,
                    &inbox::handle(r),
                    s(body, "work"),
                    s(body, "title"),
                    subtitle,
                    requester,
                    phase_label.to_ascii_uppercase(),
                    Vec::new(),
                    &member_files,
                    &cues,
                );
                (
                    !matches!(state, "open" | "in_progress"),
                    std::cmp::Reverse(body["updated"].as_i64()),
                    entry,
                )
            })
            .collect::<Vec<_>>();
        request_rows.sort_by_key(|(closed, updated, _)| (*closed, *updated));
        let mut requests = request_rows.into_iter().peekable();
        while requests.peek().is_some_and(|(closed, _, _)| !closed) {
            if let Some((_, _, entry)) = requests.next() {
                rows.push(entry);
            }
        }
        for r in app.records("personas") {
            let body = &r["body"];
            let id = s(body, "id");
            let author = s(body, "seed_author");
            let epoch_tag = body["epoch"]
                .as_u64()
                .filter(|&e| e > 0)
                .map(|e| format!("E{e}"))
                .unwrap_or_default();
            let subtitle = if author.is_empty() {
                "Persona".into()
            } else {
                format!("Persona  ·  Starting profile by {author}")
            };
            rows.push(Entry::new(
                Kind::Person,
                id,
                "",
                app.label(id),
                subtitle,
                id,
                epoch_tag,
                Vec::new(),
                "",
                "",
            ));
        }
        for &i in &app.home_index.deliveries {
            let r = &app.records("deliveries")[i];
            let body = &r["body"];
            let owner = s(body, "owner");
            let author = app.label(owner);
            let count = body["artifacts"].as_array().map_or(0, Vec::len);
            let count_text = counted(count as u64, "file", "files");
            let subtitle = format!("Delivery  ·  By {author}  ·  {count_text}");
            let member_files = file_names(body);
            rows.push(Entry::new(
                Kind::Delivery,
                &inbox::handle(r),
                s(body, "work"),
                s(body, "title"),
                subtitle,
                owner,
                count_text,
                Vec::new(),
                &member_files,
                s(body, "supported_use"),
            ));
        }
        for activity in &app.home_index.activities {
            let mut names = activity
                .members
                .iter()
                .map(|id| app.label(id).to_owned())
                .collect::<Vec<_>>();
            for role in &activity.roles {
                let label = format!("{} · {}", role.operator, role.label);
                rows.push(Entry::new(
                    Kind::TaskRole,
                    &role.reference,
                    &activity.id,
                    &label,
                    format!("Human role  ·  {}", activity.title),
                    "",
                    "HUMAN ROLE".to_owned(),
                    Vec::new(),
                    "",
                    &role.note,
                ));
                names.push(label);
            }
            let names = names.join(", ");
            let (kind_label, kind_badge) = if activity.kind == "social" {
                ("Conversation", "CONVERSATION")
            } else {
                ("Activity", "ACTIVITY")
            };
            let subtitle = if names.is_empty() {
                kind_label.into()
            } else {
                format!("{kind_label}  ·  {names}")
            };
            let persona_members: Vec<String> = activity
                .members
                .iter()
                .filter(|id| app.is_persona(id))
                .take(3)
                .cloned()
                .collect();
            rows.push(Entry::new(
                Kind::Activity,
                &activity.id,
                &activity.id,
                &activity.title,
                subtitle,
                "",
                kind_badge.to_owned(),
                persona_members,
                &names,
                &activity.phase,
            ));
        }
        for asset in &app.snapshot.assets {
            let body = &asset["body"];
            let reference = s(asset, "reference");
            let (state, state_badge) = if body["retired"] == true {
                ("Retired", "RETIRED")
            } else if asset["current"] == true {
                ("Current", "")
            } else {
                ("Earlier edition", "EARLIER")
            };
            let author_id = body["last_content_author"]
                .as_str()
                .filter(|a| !a.is_empty())
                .unwrap_or_else(|| s(body, "owner"));
            let mut subtitle = format!("File  ·  {}  ·  {state}", edition(reference));
            if !author_id.is_empty() {
                subtitle.push_str(&format!("  ·  By {}", app.label(author_id)));
            }
            let path = files[reference];
            let cues_text = if body["cues"].is_null() {
                s(asset, "media").to_owned()
            } else {
                format!("{}\n{}", body["cues"], s(asset, "media"))
            };
            rows.push(Entry::new(
                Kind::File,
                reference,
                s(body, "work"),
                if path.is_empty() { reference } else { path },
                subtitle,
                author_id,
                state_badge.to_owned(),
                Vec::new(),
                "",
                &cues_text,
            ));
        }
        for (reference, file) in &self.earlier {
            if files.contains_key(reference.as_str()) {
                continue;
            }
            let subtitle = format!(
                "File  ·  {}  ·  Earlier edition  ·  Recorded by {}",
                edition(reference),
                app.label(&file.recorded_by)
            );
            rows.push(Entry::new(
                Kind::File,
                reference,
                &file.work,
                &file.path,
                subtitle,
                &file.recorded_by,
                "EARLIER".to_owned(),
                Vec::new(),
                "",
                "",
            ));
        }
        rows.extend(requests.map(|(_, _, entry)| entry));
    }

    fn matches_query(&self, e: &Entry, query: &str, tokens: &[&str], exact: bool) -> bool {
        if exact {
            e.reference.to_lowercase() == query
        } else {
            let activity = self.activity_titles.get(&e.work);
            tokens
                .iter()
                .all(|t| e.search.contains(t) || activity.is_some_and(|a| a.contains(t)))
        }
    }

    pub fn kind_counts(&self, query: &str) -> (usize, [usize; 6]) {
        let query = query.trim().to_lowercase();
        let tokens = query.split_whitespace().collect::<Vec<_>>();
        let exact = is_exact_reference(&query, &tokens);
        let mut total = 0usize;
        let mut counts = [0usize; 6];
        for e in &self.entries {
            if !self.matches_query(e, &query, &tokens, exact) {
                continue;
            }
            total += 1;
            if let Some(pos) = Kind::FILTERS.iter().position(|&k| k == e.kind) {
                counts[pos] += 1;
            }
        }
        (total, counts)
    }

    pub fn match_reason(&self, entry_idx: usize, query: &str) -> Option<MatchReason> {
        let query = query.trim().to_lowercase();
        let tokens = query.split_whitespace().collect::<Vec<_>>();
        if tokens.is_empty() {
            return None;
        }
        let e = self.entries.get(entry_idx)?;
        if is_exact_reference(&query, &tokens) {
            return Some(MatchReason::Reference);
        }
        if tokens.iter().all(|t| e.title_folded.contains(t)) {
            return Some(if e.kind == Kind::File {
                MatchReason::Filename
            } else {
                MatchReason::Title
            });
        }
        if !e.members_folded.is_empty() && tokens.iter().all(|t| e.members_folded.contains(t)) {
            return Some(MatchReason::Member);
        }
        if !e.cues_folded.is_empty() && tokens.iter().all(|t| e.cues_folded.contains(t)) {
            return Some(MatchReason::Cue);
        }
        if tokens.iter().all(|t| e.reference_folded.contains(t)) {
            return Some(MatchReason::Reference);
        }
        let activity = self.activity_titles.get(&e.work);
        if activity.is_some_and(|a| tokens.iter().all(|t| a.contains(t))) {
            return Some(MatchReason::Activity);
        }
        if tokens.iter().all(|t| e.subtitle_folded.contains(t)) {
            return Some(MatchReason::Detail);
        }
        // Multi-token hit spanning fields: report the specific non-title field that matched.
        if tokens
            .iter()
            .any(|t| !e.title_folded.contains(t) && e.members_folded.contains(t))
        {
            Some(MatchReason::Member)
        } else if tokens
            .iter()
            .any(|t| !e.title_folded.contains(t) && e.cues_folded.contains(t))
        {
            Some(MatchReason::Cue)
        } else if tokens
            .iter()
            .any(|t| !e.title_folded.contains(t) && e.reference_folded.contains(t))
        {
            Some(MatchReason::Reference)
        } else if activity
            .is_some_and(|a| tokens.iter().any(|t| !e.title_folded.contains(t) && a.contains(t)))
        {
            Some(MatchReason::Activity)
        } else if e.kind == Kind::File && tokens.iter().any(|t| e.title_folded.contains(t)) {
            Some(MatchReason::Filename)
        } else {
            Some(MatchReason::Detail)
        }
    }

    pub fn search(&self, query: &str, kind: Option<Kind>) -> Vec<usize> {
        let query = query.trim().to_lowercase();
        let tokens = query.split_whitespace().collect::<Vec<_>>();
        let exact = is_exact_reference(&query, &tokens);
        let mut hits: Vec<_> = self
            .entries
            .iter()
            .enumerate()
            .filter(|(_, e)| kind.is_none_or(|k| k == e.kind))
            .filter(|(_, e)| self.matches_query(e, &query, &tokens, exact))
            .map(|(i, _)| i)
            .collect();
        if !tokens.is_empty() && !exact {
            hits.sort_by_key(|&i| {
                let e = &self.entries[i];
                if e.title_folded == query {
                    0
                } else if e.title_folded.starts_with(&query) {
                    1
                } else if tokens.iter().all(|t| e.title_folded.contains(t)) {
                    2
                } else {
                    3
                }
            });
        }
        hits
    }
}

fn is_exact_reference(query: &str, tokens: &[&str]) -> bool {
    tokens.len() == 1
        && query.split_once(':').is_some_and(|(kind, id)| {
            matches!(
                kind,
                "asset" | "delivery" | "human_request" | "human_task_role"
            ) && id
                .rsplit_once('@')
                .is_some_and(|(id, n)| !id.is_empty() && n.parse::<u64>().is_ok())
        })
}

fn edition(reference: &str) -> String {
    reference.rsplit_once('@').map_or_else(
        || "Edition unavailable".into(),
        |(_, n)| format!("Revision {n}"),
    )
}
