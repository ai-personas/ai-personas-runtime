//! Shared clarification is attributed work context, not consent or a mandate.
//! Original questions, replies and owner conclusions retain separate lineage.
use super::*;


#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct QuestionInput {
    pub id: String,
    /// Any existing persona or configured local inbox. Work membership is not required.
    pub addressee: String,
    pub text: String,
    pub why: String,
    pub affected_claims: Vec<String>,
    pub evidence_needed: String,
    /// Explain why this person's consent, private input or observation is needed.
    /// None means peers may offer useful clarification; human consent remains separately attributed.
    pub human_input_required: Option<String>,
    /// A working conditional interpretation, distinct from outside confirmation.
    pub provisional_interpretation: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct QuestionReplyInput {
    pub id: String,
    pub question: String,
    /// The supplied question_work. Omission means this invocation's work.
    /// Replying from another work creates no participation in the question's work.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub question_work: Option<String>,
    /// Copy the immutable question_revision from CONTROL.shared_questions.
    pub question_revision: String,
    pub text: String,
    /// Explain the attributed observation, option or inference supporting this reply.
    /// Recorded as the replier's attributed rationale, distinct from external records or human consent.
    pub basis: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum QuestionDisposition {
    Provisional,
    Answered,
    Blocked,
    Withdrawn,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum QuestionReplyDisposition {
    Used,
    Declined,
    Unresolved,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct QuestionReplyAccount {
    pub disposition: QuestionReplyDisposition,
    pub reason: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct QuestionConclusionInput {
    pub question: String,
    /// The supplied question_work. Omission means this invocation's work.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub question_work: Option<String>,
    /// Copy review_revision from the complete current supplied question view.
    pub review_revision: String,
    pub disposition: QuestionDisposition,
    pub conclusion: String,
    /// Account explicitly for every reply ID in the current supplied view.
    pub replies: BTreeMap<String, QuestionReplyAccount>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Origin {
    author: String,
    source_principal: String,
    invocation: Option<String>,
    /// Actual authoring context, separate from the question's retained work.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    work: Option<String>,
    at_unix: i64,
    audience: BTreeSet<String>,
    exposure: Exposure,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Reply {
    input: QuestionReplyInput,
    origin: Origin,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Conclusion {
    input: QuestionConclusionInput,
    origin: Origin,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Question {
    input: QuestionInput,
    origin: Origin,
    replies: Vec<Reply>,
    conclusions: Vec<Conclusion>,
}

fn question_revision(question: &Question) -> Result<String> {
    digest(&(&question.input, &question.origin))
}

fn visible(state: &State, origin: &Origin, viewer: &str, a: &f::Admission) -> bool {
    let Some(author) = state.personas.get(&origin.source_principal) else {
        return false;
    };
    let mut recipient = a.clone();
    if !state.personas.contains_key(viewer) {
        if !state.config.local_recipients.contains(viewer) {
            return false;
        }
        recipient = admission(author, a.now_unix);
        recipient.audience = BTreeSet::from([viewer.into()]);
    }
    exposure_permitted(state, &origin.exposure, &recipient)
}

fn attribution(origin: &Origin) -> Value {
    json!({"author":origin.author,"invocation":origin.invocation,"at_unix":origin.at_unix,
        "causal_work":origin.work,
        "origin":if origin.invocation.is_some() {"persona_invocation"} else {"local_requester_input"},
        "independently_authenticated":false})
}

fn append_view(
    state: &State,
    work: &str,
    viewer: &str,
    a: &f::Admission,
    exposure: &mut Exposure,
    items: &mut Vec<Value>,
    related_only: bool,
    requested: &BTreeSet<(String, String)>,
) -> Result<()> {
    let questions = &state.work_meta[work].questions;
    for question in questions.values() {
        let selected = requested.contains(&(work.to_owned(), question.input.id.clone()));
        if related_only && !selected && question.origin.author != viewer
            && question.input.addressee != viewer
            && !question.replies.iter().any(|reply| reply.origin.author == viewer)
        {
            continue;
        }
        if !visible(state, &question.origin, viewer, a) {
            items.push(json!({"status":"withheld_unavailable"}));
            continue;
        }
        extend_exposure(exposure, &question.origin.exposure);
        let mut complete = true;
        let mut replies = Vec::new();
        for reply in &question.replies {
            if visible(state, &reply.origin, viewer, a) {
                extend_exposure(exposure, &reply.origin.exposure);
                replies.push(json!({"input":reply.input,"attribution":attribution(&reply.origin)}));
            } else {
                complete = false;
                replies.push(json!({"status":"withheld_unavailable"}));
            }
        }
        let mut conclusions = Vec::new();
        for conclusion in &question.conclusions {
            if visible(state, &conclusion.origin, viewer, a) {
                extend_exposure(exposure, &conclusion.origin.exposure);
                conclusions.push(
                    json!({"input":conclusion.input,"attribution":attribution(&conclusion.origin)}),
                );
            } else {
                complete = false;
                conclusions.push(json!({"status":"withheld_unavailable"}));
            }
        }
        let last = question.conclusions.last();
        let pending = question.replies.iter().any(|reply| {
            last.and_then(|c| c.input.replies.get(&reply.input.id))
                .is_none_or(|account| account.disposition == QuestionReplyDisposition::Unresolved)
        });
        let owner_review_pending = last.is_none() || pending;
        // Keep outstanding decisions visible across work. Merely having
        // answered an older thread does not make its full history current need.
        let needs_attention = (question.origin.author == viewer && owner_review_pending)
            || (question.input.addressee == viewer
                && !question.replies.iter().any(|reply| reply.origin.author == viewer)
                && last.is_none_or(|c| !matches!(c.input.disposition,
                    QuestionDisposition::Answered | QuestionDisposition::Withdrawn)));
        if related_only && !selected && !needs_attention {
            items.push(json!({
                "question_work":work,"question_id":question.input.id,
                "text":question.input.text,"question_revision":question_revision(question)?,
                "owner":question.origin.author,"addressee":question.input.addressee,
                "attribution":attribution(&question.origin),
                "owner_review_pending":if complete {Some(owner_review_pending)} else {None},
                "latest_disposition":if complete {last.map(|c| &c.input.disposition)} else {None},
                "reply_count":replies.len(),"conclusion_count":conclusions.len(),
                "body_supplied":false,"thread_complete":false,
                "read_command":{"kind":"read_question","question_work":work,"question":question.input.id}
            }));
            continue;
        }
        items.push(json!({
            "question_work":work,
            "question":question.input,"question_revision":question_revision(question)?,
            "attribution":attribution(&question.origin),"owner":question.origin.author,
            "follow_through":"original_author_retains_question",
            "author_accepted_on_question_work":state.board.work(&w::WorkId(work.into()))?
                .acceptance(&w::PersonaId(question.origin.author.clone())).is_some(),
            "replies":replies,"conclusions":conclusions,
            "review_revision":if complete {Some(digest(question)?)} else {None},
            "owner_review_pending":if complete {Some(owner_review_pending)} else {None},
            "body_supplied":true,"thread_complete":complete
        }));
    }
    Ok(())
}

fn projected_view(items: Vec<Value>) -> Value {
    if items.is_empty() { return Value::Null; }
    json!({"interface":"shared-questions-v1","items":items,
        "rule":"Questions and replies remain retained after inbox acknowledgment. Full views are supplied for this work, outstanding owner review, unanswered questions addressed to you, and explicit reads. body_supplied=true identifies the question body; thread_complete separately reports whether every reply and conclusion is available. Missing entries remain explicit placeholders and prevent a current review revision. Other related threads supply metadata only: body_supplied=false supplies summary fields rather than the question's evidence, replies or conclusions. To read one, copy its read_command as work_command.inputs; the next input supplies the current full view, including any unavailability markers. This request lasts until supplied in an accepted decision, without selecting a permanent history. No read is needed when the full thread is already supplied. Copy question_work with the exact question and revision when answering or concluding from another work. Attribution identifies actual authoring work separately. Asking, answering and reading create no participation or continuation in another work. The original author assesses every reply's basis with conclude_question and an explicit account per reply. A source citation records the reference separately from whether its body was supplied or read. A later reply creates a new outstanding author decision. Asking does not create a blocking dependency or wake. Choose useful independent progress, provisional interpretation, waiting or stopping yourself. Human-only input or consent remains attributed to the named human rather than inferred from peer replies or silence. Conclusions are attributed interpretations by the question owner, distinct from mandate changes, external confirmation, consent, releases or formal permission. Keep affected claims conditional and revisit them when new input arrives."})
}

pub(crate) fn view(state: &State, work: &str, viewer: &str, a: &f::Admission,
    exposure: &mut Exposure) -> Result<Value>
{
    let mut items = Vec::new();
    append_view(state, work, viewer, a, exposure, &mut items, false, &BTreeSet::new())?;
    Ok(projected_view(items))
}

pub(super) fn context_view(state: &State, work: &str, viewer: &str, a: &f::Admission,
    exposure: &mut Exposure, observation_ids: &[String]) -> Result<Value>
{
    let requested: BTreeSet<_> = observation_ids.iter().filter_map(|id| {
        let observation = state.observations.get(id)?;
        if observation.kind != "question_context_request" || observation.actor != viewer
            || observation.work != work { return None; }
        Some((observation.payload["question_work"].as_str()?.to_owned(),
            observation.payload["question"].as_str()?.to_owned()))
    }).collect();
    let mut items = Vec::new();
    for id in state.work_meta.keys() {
        append_view(state, id, viewer, a, exposure, &mut items, id != work, &requested)?;
    }
    Ok(projected_view(items))
}

fn supplied(prepared: &Prepared, work: &str, question: &Question) -> Result<Value> {
    let control = request_context::decode(prepared)?.control;
    require(
        s::sha256_bytes(prepared.prompt.as_bytes()) == prepared.prompt_sha256
            && control["actor"] == prepared.request.persona
            && control["work_id"] == prepared.request.work
            && control["invocation_id"] == prepared.request.id,
        "shared question admission mismatch",
    )?;
    let revision = question_revision(question)?;
    control["shared_questions"]["items"]
        .as_array()
        .and_then(|items| {
            items.iter().find(|item| {
                item["question"]["id"] == question.input.id
                    && item["question_work"].as_str().unwrap_or(&prepared.request.work) == work
                    && item["question_revision"] == revision
                    && item["question"]
                        == serde_json::to_value(&question.input).unwrap_or(Value::Null)
                    && item["body_supplied"] == true
            })
        })
        .cloned()
        .ok_or_else(|| held("exact question body was not supplied in this admission"))
}

fn origin(state: &State, prepared: &Prepared, now: i64) -> Result<Origin> {
    let mut audience = prepared.audience.clone();
    audience.insert(prepared.request.persona.clone());
    Ok(Origin {
        author: prepared.request.persona.clone(),
        source_principal: prepared.request.persona.clone(),
        invocation: Some(prepared.request.id.clone()),
        work: Some(prepared.request.work.clone()),
        at_unix: now,
        audience,
        exposure: expanded_exposure(state, prepared_exposure(prepared)?)?,
    })
}

pub(super) fn validate(action: &WorkAction) -> Result<()> {
    match action {
        WorkAction::AskQuestion(input) => {
            p::check_id(&input.id, "question.id")?;
            identity(&input.addressee)?;
            for value in [&input.text, &input.why, &input.evidence_needed] {
                text(value, 4096)?;
            }
            for value in input
                .affected_claims
                .iter()
                .chain(input.human_input_required.iter())
                .chain(input.provisional_interpretation.iter())
            {
                text(value, 4096)?;
            }
        }
        WorkAction::AnswerQuestion(input) => validate_reply(input)?,
        WorkAction::ReadQuestion { question_work, question } => {
            identity(question_work)?;
            p::check_id(question, "question.id")?;
        }
        WorkAction::ConcludeQuestion(input) => {
            p::check_id(&input.question, "question.id")?;
            if let Some(work) = &input.question_work { identity(work)?; }
            text(&input.review_revision, 64)?;
            text(&input.conclusion, 8192)?;
            for (id, account) in &input.replies {
                p::check_id(id, "question.reply")?;
                text(&account.reason, 4096)?;
            }
            require(
                input.disposition != QuestionDisposition::Answered
                    || input
                        .replies
                        .values()
                        .all(|r| r.disposition != QuestionReplyDisposition::Unresolved),
                "answered question cannot leave a reply unresolved",
            )?;
        }
        _ => (),
    }
    Ok(())
}

pub(crate) fn validate_reply(input: &QuestionReplyInput) -> Result<()> {
    p::check_id(&input.id, "question.reply.id")?;
    p::check_id(&input.question, "question.reply.question")?;
    if let Some(work) = &input.question_work { identity(work)?; }
    text(&input.question_revision, 64)?;
    text(&input.text, 8192)?;
    text(&input.basis, 4096)
}

fn recipient_admission(state: &State, work: &str, viewer: &str, now: i64) -> Result<f::Admission> {
    if let Some(persona) = state.personas.get(viewer) {
        return Ok(admission(persona, now));
    }
    require(
        state.config.local_recipients.contains(viewer),
        "question recipient unavailable",
    )?;
    // Local requester inspection uses the same source-principal and audience
    // distinction as local message delivery; it grants no source-body access.
    let owner = state.work_meta[work]
        .questions
        .values()
        .next()
        .map(|q| &q.origin.author)
        .or_else(|| {
            state
                .board
                .work(&w::WorkId(work.into()))
                .ok()
                .and_then(|w| w.participants.keys().next())
                .map(|p| &p.0)
        })
        .ok_or_else(|| held("question work has no source principal"))?;
    let mut a = admission(&state.personas[owner], now);
    a.audience = BTreeSet::from([viewer.into()]);
    Ok(a)
}

fn viewers(state: &State, work: &str, question: &Question) -> Result<BTreeSet<String>> {
    let mut recipients: BTreeSet<String> = state
        .board
        .work(&w::WorkId(work.into()))?
        .participants
        .keys()
        .map(|p| p.0.clone())
        .collect();
    recipients.insert(state.work_meta[work].intake_operator.clone());
    recipients.insert(question.input.addressee.clone());
    recipients.insert(question.origin.author.clone());
    recipients.extend(question.replies.iter().map(|reply| reply.origin.author.clone()));
    Ok(recipients)
}

fn validate_views(state: &State, work: &str, now: i64) -> Result<()> {
    let mut recipients = BTreeSet::new();
    for question in state.work_meta[work].questions.values() {
        recipients.extend(viewers(state, work, question)?);
    }
    for viewer in recipients {
        let a = recipient_admission(state, work, &viewer, now)?;
        view(state, work, &viewer, &a, &mut Exposure::default())?;
    }
    Ok(())
}

pub(super) fn apply(
    state: &mut State,
    prepared: &Prepared,
    operation_id: &str,
    action: &WorkAction,
    now: i64,
) -> Result<()> {
    validate(action)?;
    let work = match action {
        WorkAction::ReadQuestion { question_work, .. } => Some(question_work.as_str()),
        WorkAction::AnswerQuestion(input) => input.question_work.as_deref(),
        WorkAction::ConcludeQuestion(input) => input.question_work.as_deref(),
        _ => None,
    }.unwrap_or(&prepared.request.work);
    require(state.work_meta.contains_key(work), "question work unavailable")?;
    let actor = &prepared.request.persona;
    require(
        prepared.request.mode == Mode::Ordinary,
        "shared clarification requires an ordinary decision",
    )?;
    let authored = origin(state, prepared, now)?;
    match action {
        WorkAction::ReadQuestion { question, .. } => {
            let question = state.work_meta[work].questions.get(question)
                .ok_or_else(|| held("question unavailable"))?;
            require(visible(state, &question.origin, actor,
                &admission(&state.personas[actor], now)), "question unavailable")?;
            let payload = json!({"question_work":work,"question":question.input.id,
                "requested_question_revision":question_revision(question)?,
                "result":"next_input_current_full_thread"});
            let inherited = question.origin.exposure.clone();
            add_observation(state, prepared, operation_id, "question_context_request",
                payload, Vec::new(), Vec::new(), now)?;
            let id = observation_id(&prepared.request.id, "question_context_request", operation_id);
            extend_exposure(state.observations.get_mut(&id).unwrap().exposure.as_mut().unwrap(), &inherited);
            return Ok(());
        }
        WorkAction::AskQuestion(input) => {
            require(
                !state.work_meta[work].questions.contains_key(&input.id),
                "question identity already retained",
            )?;
            let a = recipient_admission(state, work, &input.addressee, now)?;
            require(
                visible(state, &authored, &input.addressee, &a),
                "question addressee cannot receive this derived question",
            )?;
            state.work_meta.get_mut(work).unwrap().questions.insert(
                input.id.clone(),
                Question {
                    input: input.clone(),
                    origin: authored,
                    replies: Vec::new(),
                    conclusions: Vec::new(),
                },
            );
        }
        WorkAction::AnswerQuestion(input) => {
            let question = state.work_meta[work]
                .questions
                .get(&input.question)
                .ok_or_else(|| held("question unavailable"))?;
            require(
                visible(
                    state,
                    &question.origin,
                    actor,
                    &admission(&state.personas[actor], now),
                ),
                "question is no longer permitted",
            )?;
            supplied(prepared, work, question)?;
            require(
                input.question_revision == question_revision(question)?
                    && !question.replies.iter().any(|r| r.input.id == input.id),
                "question reply identity or revision mismatch",
            )?;
            state
                .work_meta
                .get_mut(work)
                .unwrap()
                .questions
                .get_mut(&input.question)
                .unwrap()
                .replies
                .push(Reply {
                    input: input.clone(),
                    origin: authored,
                });
        }
        WorkAction::ConcludeQuestion(input) => {
            let question = state.work_meta[work]
                .questions
                .get(&input.question)
                .ok_or_else(|| held("question unavailable"))?;
            let mut current_exposure = Exposure::default();
            let current_view = view(
                state,
                work,
                actor,
                &admission(&state.personas[actor], now),
                &mut current_exposure,
            )?;
            let current = supplied(prepared, work, question)?;
            require(question.origin.author == *actor && input.review_revision == digest(question)?
                && current["review_revision"] == input.review_revision
                && current_view["items"].as_array().is_some_and(|items| items.contains(&current))
                && input.replies.len() == question.replies.len()
                && question.replies.iter().all(|r| input.replies.contains_key(&r.input.id)),
                "question conclusion requires the owner, exact complete current review and every reply account")?;
            for viewer in viewers(state, work, question)? {
                let a = recipient_admission(state, work, &viewer, now)?;
                let prior_visible = visible(state, &question.origin, &viewer, &a)
                    || question
                        .replies
                        .iter()
                        .any(|r| visible(state, &r.origin, &viewer, &a));
                require(!prior_visible || visible(state,&authored,&viewer,&a), "question conclusion would narrow previously readable question or reply access; preserve the original records and communicate any restricted conclusion separately")?;
            }
            state
                .work_meta
                .get_mut(work)
                .unwrap()
                .questions
                .get_mut(&input.question)
                .unwrap()
                .conclusions
                .push(Conclusion {
                    input: input.clone(),
                    origin: authored,
                });
        }
        _ => return Err(invalid("not a shared question action")),
    }
    validate_views(state, work, now)
}

/// Called after the board transition so notifications can satisfy existing
/// message waits without invalidating that transition's version guard.
pub(super) fn deliver_changes(
    state: &mut State,
    previous: &State,
    prepared: &Prepared,
    now: i64,
) -> Result<()> {
    let mut events = Vec::new();
    for (work, meta) in &state.work_meta {
        for (id, question) in &meta.questions {
            let before = previous.work_meta.get(work).and_then(|meta| meta.questions.get(id));
            let recipients = viewers(state, work, question)?;
            if before.is_none() {
                events.push((
                    work.clone(), recipients.clone(),
                    bounded_composite_id("shared-question", &[work, id]),
                    json!({"kind":"shared_question","question_work":work,
                        "question_revision":question_revision(question)?,"question":question.input,
                        "attribution":attribution(&question.origin)}),
                    question.origin.clone(),
                ));
            }
            for reply in question
                .replies
                .iter()
                .skip(before.map_or(0, |q| q.replies.len()))
            {
                events.push((
                    work.clone(), recipients.clone(),
                    bounded_composite_id("shared-question-reply", &[work, id, &reply.input.id]),
                    json!({"kind":"shared_question_reply","question_work":work,
                        "reply":reply.input,"attribution":attribution(&reply.origin)}),
                    reply.origin.clone(),
                ));
            }
            for (index, conclusion) in question
                .conclusions
                .iter()
                .enumerate()
                .skip(before.map_or(0, |q| q.conclusions.len()))
            {
                events.push((
                    work.clone(), recipients.clone(),
                    bounded_composite_id("shared-question-conclusion", &[work, id, &index.to_string()]),
                    json!({"kind":"shared_question_conclusion","question_work":work,
                        "conclusion":conclusion.input,"attribution":attribution(&conclusion.origin)}),
                    conclusion.origin.clone(),
                ));
            }
        }
    }
    for (work, recipients, suffix, payload, origin) in events {
        require(
            origin.invocation.as_ref() == Some(&prepared.request.id),
            "question notification origin mismatch",
        )?;
        let body = serde_json::to_string(&payload)?;
        for recipient in recipients {
            if recipient == prepared.request.persona {
                continue;
            }
            let a = recipient_admission(state, &work, &recipient, now)?;
            if visible(state, &origin, &recipient, &a) {
                deposit_message_for_thread(
                    state,
                    prepared,
                    &suffix,
                    &recipient,
                    "Shared work clarification",
                    &body,
                    &message_references::References::default(),
                    Some(&work),
                    now,
                )?;
            }
        }
    }
    Ok(())
}

pub(crate) fn operator_view(state: &State, operator: &str, work: &str, now: i64) -> Result<Value> {
    let meta = state
        .work_meta
        .get(work)
        .ok_or_else(|| held("question work unavailable"))?;
    require(
        meta.intake_operator == operator,
        "question inspection requires the work requester",
    )?;
    let a = recipient_admission(state, work, operator, now)?;
    let mut inherited = work_exposure(state, work)?;
    require(
        exposure_permitted(state, &inherited, &a),
        "question work unavailable to requester",
    )?;
    view(state, work, operator, &a, &mut inherited)
}

pub(crate) fn operator_reply_received(
    state: &mut State,
    operator: &str,
    work: &str,
    input: &QuestionReplyInput,
    received_at_unix: i64,
    now: i64,
) -> Result<bool> {
    require(received_at_unix >= 0 && now >= 0, "negative question reply time")?;
    validate_reply(input)?;
    require(input.question_work.as_deref().unwrap_or(work) == work,
        "requester reply names a different question work")?;
    operator_view(state, operator, work, now)?;
    let question = state.work_meta[work]
        .questions
        .get(&input.question)
        .ok_or_else(|| held("question unavailable"))?;
    let a = recipient_admission(state, work, operator, now)?;
    require(
        visible(state, &question.origin, operator, &a)
            && question_revision(question)? == input.question_revision,
        "requester reply requires its exact currently permitted question",
    )?;
    if let Some(old) = question.replies.iter().find(|r| r.input.id == input.id) {
        require(
            old.origin.author == operator
                && old.origin.invocation.is_none()
                && digest(&old.input)? == digest(input)?,
            "question reply identity conflict",
        )?;
        return Ok(true);
    }
    let mut inherited = work_exposure(state, work)?;
    extend_exposure(&mut inherited, &question.origin.exposure);
    let origin = Origin {
        author: operator.into(),
        source_principal: question.origin.source_principal.clone(),
        invocation: None,
        work: Some(work.into()),
        at_unix: received_at_unix,
        audience: question.origin.audience.clone(),
        exposure: inherited,
    };
    state
        .work_meta
        .get_mut(work)
        .unwrap()
        .questions
        .get_mut(&input.question)
        .unwrap()
        .replies
        .push(Reply {
            input: input.clone(),
            origin: origin.clone(),
        });
    validate_views(state, work, now)?;
    let recipients = viewers(state, work, &state.work_meta[work].questions[&input.question])?;
    for recipient in recipients {
        let Some(persona) = state.personas.get(&recipient) else {
            continue;
        };
        if !visible(state, &origin, &recipient, &admission(persona, now)) {
            continue;
        }
        let receiving_work = requester_results::observation_work(state, work, &recipient)?;
        let id = bounded_composite_id(
            "question-requester-reply",
            &[work, &input.question, &input.id, &recipient],
        );
        require(
            !state.observations.contains_key(&id),
            "question reply observation identity conflict",
        )?;
        state.observations.insert(
            id.clone(),
            Observation {
                id: id.clone(),
                actor: recipient.clone(),
                work: receiving_work.clone(),
                invocation: None,
                kind: "shared_question_requester_reply".into(),
                at_unix: received_at_unix,
                payload: json!({"question_work":work,"reply":input,"attribution":attribution(&origin)}),
                sources: Vec::new(),
                exposure: Some(origin.exposure.clone()),
                qualified_roots: Vec::new(),
                qualification_sources: None,
            },
        );
        state
            .personas
            .get_mut(&recipient)
            .unwrap()
            .focus
            .entry(receiving_work.clone())
            .or_default()
            .pending_observations
            .push(id.clone());
        if state.work_meta[&receiving_work].intake_operator == operator {
            requester_wait::satisfy(state, &id, operator, now)?;
        }
    }
    Ok(false)
}
