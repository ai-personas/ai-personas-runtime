//! Immutable requester answers, delivered by the existing foreground owner.
use super::*;
use super::super::feedback::{
    change, deliver_queued, has_pending_queued, read_inbox, try_deliver_after_enqueue,
    InboxSpec, QueuedRecord,
};

const INBOX: &str = "shared-question-answer-inbox-v1";
const INPUT: &str = "shared-question-answer-input-v1";

#[derive(Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum Delivery {
    Queued,
    Delivered { at_unix: i64, existing_waits_satisfied: usize },
    Unavailable { at_unix: i64, reason: String },
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Answer {
    operator: String,
    input: QuestionAnswerInput,
    received_at_unix: i64,
    received_runtime: s::ObjectRef,
    sequence: u64,
    delivery: Delivery,
}

impl QueuedRecord for Answer {
    type Delivered = usize;

    const SPEC: InboxSpec = InboxSpec {
        inbox_id: INBOX,
        input_kind: INPUT,
        inbox_kind_error: "question answer inbox kind changed",
        lease_missing_error: "question answer delivery lease missing",
        queue_binding_error: "question answer queue binding changed",
    };

    fn load(records: &s::RuntimeInspection<'_, '_>, key: &str) -> Result<(s::StoredObject, Self)> {
        answer(records, key)
    }
    fn sequence(&self) -> u64 {
        self.sequence
    }
    fn is_queued(&self) -> bool {
        matches!(self.delivery, Delivery::Queued)
    }
    fn work(&self) -> &str {
        &self.input.work
    }
    fn install(&self, state: &mut State, saved: &Saved, now: i64) -> Result<usize> {
        admission_extension::authorize(state, saved, &self.operator)?;
        let before: usize = state.board.works().values().map(|work| work.events.len()).sum();
        let replayed = questions::operator_reply_received(
            state,
            &self.operator,
            &self.input.work,
            &self.input.reply,
            self.received_at_unix,
            now,
        )?;
        if !replayed {
            state.operator_events.push(json!({"kind":"shared_question_reply","operator":self.operator,
                "work":self.input.work,"question":self.input.reply.question,"reply":self.input.reply.id,
                "received_at_unix":self.received_at_unix,"at_unix":now}));
        }
        Ok(state
            .board
            .works()
            .values()
            .map(|work| work.events.len())
            .sum::<usize>()
            .saturating_sub(before))
    }
    fn mark_delivered(&mut self, now: i64, existing_waits_satisfied: usize) {
        self.delivery = Delivery::Delivered { at_unix: now, existing_waits_satisfied };
    }
    fn mark_unavailable(&mut self, now: i64, reason: String) {
        self.delivery = Delivery::Unavailable { at_unix: now, reason };
    }
}

fn id(operator: &str, input: &QuestionAnswerInput) -> Result<String> {
    Ok(format!("shared-question-answer-input:{}", digest(&(
        operator, &input.work, &input.reply.question, &input.reply.id,
    ))?))
}

fn answer(records: &s::RuntimeInspection<'_, '_>, key: &str) -> Result<(s::StoredObject, Answer)> {
    let head = records.object(key)?.ok_or_else(|| held("queued question answer missing"))?;
    require(head.kind == INPUT, "question answer input kind changed")?;
    let value: Answer = serde_json::from_value(head.body.clone())?;
    value.input.validate()?;
    identity(&value.operator)?;
    require(id(&value.operator, &value.input)? == head.id && value.received_at_unix >= 0
        && value.sequence > 0 && value.received_runtime.id == STATE_ID
        && value.received_runtime.revision > 0, "question answer receipt binding changed")?;
    Ok((head, value))
}

fn view(answer: &Answer, replayed: bool) -> Value {
    let waits = match &answer.delivery {
        Delivery::Delivered { existing_waits_satisfied, .. } => *existing_waits_satisfied,
        _ => 0,
    };
    json!({"work":answer.input.work,"question":answer.input.reply.question,"reply":answer.input.reply.id,
        "received_at_unix":answer.received_at_unix,"delivery":answer.delivery,
        "queued":matches!(answer.delivery, Delivery::Queued),"replayed":replayed,
        "inference_performed":false,"persona_resumed":false,"existing_waits_satisfied":waits,
        "changes_mandate_or_consent":false,"budget_reset":false})
}

pub(super) fn submit(app: &mut Runtime, operator: &str, input: &QuestionAnswerInput, now: i64) -> Result<Value> {
    input.validate()?;
    identity(operator)?;
    require(now >= 0, "negative question answer time")?;
    let key = id(operator, input)?;
    let result = app.store.work_input_transaction(None, |runtime, launch, records| {
        let mut candidate = Runtime::decode_inspection_state(&runtime)?;
        admission_extension::authorize(&candidate, &decode_saved(&launch)?, operator)?;
        questions::operator_view(&candidate, operator, &input.work, now)?;
        if records.object(&key)?.is_some() {
            let (_, old) = answer(records, &key)?;
            require(old.operator == operator && digest(&old.input)? == digest(input)?,
                "question answer identity conflict")?;
            return Ok::<_, RuntimeError>((view(&old, true), Vec::new()));
        }
        // Validate the exact visible question and reply on a private candidate.
        // No observation or event enters an already admitted model input.
        questions::operator_reply_received(&mut candidate, operator, &input.work, &input.reply, now, now)?;
        let (head, mut inbox) = read_inbox::<Answer>(records)?;
        inbox.sequence = increment(inbox.sequence)?;
        let answer = Answer { operator: operator.into(), input: input.clone(), received_at_unix: now,
            received_runtime: runtime.exact_ref()?, sequence: inbox.sequence, delivery: Delivery::Queued };
        inbox.pending.insert(answer.sequence, key.clone());
        Ok((view(&answer, false), vec![change(None, &key, INPUT, &answer)?,
            change(head.as_ref(), INBOX, INBOX, &inbox)?]))
    })??;
    try_deliver_after_enqueue::<Answer>(app, result, now, |_, records, replayed| {
        let (_, retained) = answer(records, &key)?;
        Ok(view(&retained, replayed))
    })
}

pub(super) fn has_pending(app: &mut Runtime) -> Result<bool> {
    has_pending_queued::<Answer>(app)
}

pub(super) fn deliver(app: &mut Runtime, owner: &s::ExecutionOwner, now: i64) -> Result<usize> {
    deliver_queued::<Answer>(app, owner, now)
}

pub(super) fn append_view(records: &s::RuntimeInspection<'_, '_>, operator: &str, work: &str, value: &mut Value) -> Result<()> {
    let (_, inbox) = read_inbox::<Answer>(records)?;
    let mut inputs = Vec::new();
    for key in inbox.pending.values().chain(inbox.unavailable.values()) {
        let (_, answer) = answer(records, key)?;
        if answer.operator == operator && answer.input.work == work {
            inputs.push(view(&answer, true));
        }
    }
    value["answer_delivery"] = json!(inputs);
    Ok(())
}
