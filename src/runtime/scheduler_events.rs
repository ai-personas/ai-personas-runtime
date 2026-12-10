//! Ordinary foreground scheduling, local dependencies, and event delivery.
use super::*;

const SCHEDULER_ID: &str = "runtime-ordinary-scheduler-v1";

const SCHEDULER_ASSUMPTIONS: &str = "Explicit progressing caller; requested inspection page sizes; successful durable writes; continuing eligibility and actual execution ownership. Native foreground scheduling scans the complete requested work and retains a separate participant cursor for each work, without application resource quotas. Lower-level scheduler preparation creates no provider call and retains its invocation freshness checks. Consideration and preparation promise neither dispatch nor useful progress.";

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SchedulerPrepareRequest {
    pub invocation_id: String,
    pub max_considerations: usize,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SchedulerInspectRequest {
    pub max_entries: usize,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum SchedulerDisposition {
    Ineligible,
    Queued,
    Blocked { reason: String },
    Prepared { invocation_id: String },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SchedulerConsideration {
    pub work: w::WorkId,
    pub persona: w::PersonaId,
    pub version: w::Version,
    pub cause: Option<w::OpportunityCause>,
    pub at_unix: i64,
    pub disposition: SchedulerDisposition,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SchedulerState {
    pub after: Option<(w::WorkId, w::PersonaId)>,
    /// Foreground turns in one work must not reset another work's rotation.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub foreground_after: BTreeMap<String, String>,
    /// Rotate a persona's eligible work independently of other participants'
    /// completion timing. A busy actor must not always return to the same work.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub foreground_work_after: BTreeMap<String, String>,
    pub considered: u64,
    /// Last consideration operation; earlier receipts remain in Store journals.
    pub last: Vec<SchedulerConsideration>,
    /// Exact basis of the last committed foreground scan. Other scheduler
    /// operations retain this historical receipt without claiming a new scan.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_foreground_scan: Option<ForegroundScan>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ForegroundScan {
    pub runtime: s::ObjectRef,
    pub works: Vec<String>,
    pub started_after: usize,
    pub next_after: usize,
    pub visited: BTreeSet<(String, String)>,
    pub owned_invocations: BTreeSet<String>,
    pub at_unix: i64,
    pub selected: Option<(String, String)>,
    pub requires_exclusive: bool,
    /// New scans distinguish work-local acceptance from runtime-wide recovery.
    /// An older omission does not acquire the current scheduling semantics.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exclusive_scope: Option<String>,
    /// Previously selected candidate reconsidered after the affected calls settled.
    /// This is a scheduling preference, never retained eligibility or authority.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deferred_exclusive_candidate: Option<(String, String)>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub blocked_works: BTreeSet<String>,
    /// Accepted character units awaiting their exact handover, by actor/work.
    /// Their released call leases do not yet permit another actor admission or
    /// ordinary work that could change the handover's authority dependencies.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub pending_character_handovers: BTreeMap<String, String>,
    /// Fresh mechanical work preferences for actors considered in this scan.
    /// These are neither accepted continuations nor task priorities.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub persona_work_preferences: BTreeMap<String, String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SchedulerInspection {
    pub scheduler: SchedulerState,
    pub queue: Vec<SchedulerConsideration>,
    pub active_invocations: BTreeMap<String, String>,
    pub frozen: bool,
    pub assumptions: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SchedulerPrepareResult {
    pub scheduler: SchedulerState,
    pub prepared: Option<Prepared>,
    pub persisted: bool,
    pub blocked: Option<String>,
}

pub(super) struct SchedulerAdmission {
    pub(super) expected_state: s::ObjectRef,
    pub(super) change: s::Change,
}

/// A current binding copied from operator inspection. It is a freshness fence,
/// not independent authentication or authority supplied by arbitrary JSON.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkAuthority {
    pub work: String,
    pub version: w::Version,
    pub authority: w::ExactRef,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LocalEventOrigin {
    OperatorLocal,
    LocalMock,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RegisterDependencyRequest {
    pub binding: WorkAuthority,
    pub id: String,
    /// One-shot source: complete exact retained UTF-8 material, not a watch.
    pub source: p::ExactRef,
    pub participants: BTreeSet<String>,
    pub accountability: w::Accountability,
    pub origin: LocalEventOrigin,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeliverLocalEventRequest {
    pub binding: WorkAuthority,
    /// Event identity is scoped to this work, across all its dependencies.
    pub id: String,
    pub dependency_id: String,
    pub binding_revision: String,
    /// Must equal the registered source exactly; delivery cannot add a source.
    pub observation: p::ExactRef,
    /// Historical aggregate byte estimate; complete observations are delivered.
    #[serde(default)]
    pub max_delivery_bytes: usize,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LocalEventRecord {
    pub id: String,
    /// Exact original operator request, for receipt-only replay after later
    /// work-version changes. Missing legacy values grant no stale replay.
    #[serde(default)]
    pub request_hash: Option<String>,
    pub observation: p::ExactRef,
    pub operator: String,
    pub at_unix: i64,
    pub observations: BTreeMap<String, String>,
    pub navigation: Value,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LocalDependency {
    pub id: String,
    pub revision: String,
    pub key: w::EventKey,
    pub source: p::ExactRef,
    pub participants: BTreeSet<String>,
    pub accountability: w::Accountability,
    pub origin: LocalEventOrigin,
    pub registered_by: String,
    pub event: Option<LocalEventRecord>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LocalEventReceipt {
    pub id: String,
    pub dependency_id: String,
    pub duplicate: bool,
    pub delivered_to: BTreeSet<String>,
    pub independent_authentication: bool,
    pub external_subscription: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MessageWait {
    pub id: String,
    pub key: w::EventKey,
    pub authority: w::ExactRef,
    pub actor: String,
    pub from: String,
    pub activation_invocation: String,
    pub exposure: Exposure,
    pub active: bool,
    pub message: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requester_observation: Option<String>,
}

impl MessageWait {
    pub(super) fn observation_id(&self) -> Option<&String> {
        self.message.as_ref().or(self.requester_observation.as_ref())
    }
}

pub(super) fn message_wait_exposure(state: &State, work: &str, wait: &MessageWait) -> Result<Exposure> {
    require(
        wait.message.is_none() || wait.requester_observation.is_none(),
        "ambiguous message wait payload",
    )?;
    let mut exposure = work_exposure(state, work)?;
    extend_exposure(&mut exposure, &wait.exposure);
    if let Some(id) = &wait.message {
        let message = state
            .messages
            .get(id)
            .ok_or_else(|| held("message wait payload absent"))?;
        require(
            message.sender == wait.from
                && message.recipient == wait.actor
                && message.invocation != wait.activation_invocation
                && requester_results::message_observation_work(state, message)? == work,
            "message wait payload binding mismatch",
        )?;
        extend_exposure(
            &mut exposure,
            message
                .exposure
                .as_ref()
                .ok_or_else(|| held("message lineage unknown"))?,
        );
    }
    if let Some(id) = &wait.requester_observation {
        let observation = state
            .observations
            .get(id)
            .ok_or_else(|| held("requester wait payload absent"))?;
        require(
            requester_wait::matches(observation, work, &wait.actor, &wait.from),
            "requester wait payload binding mismatch",
        )?;
        extend_exposure(
            &mut exposure,
            observation
                .exposure
                .as_ref()
                .ok_or_else(|| held("requester input lineage unknown"))?,
        );
    }
    expanded_exposure(state, &exposure)
}

pub(super) fn message_wait_visible(
    state: &State,
    work: &str,
    wait: &MessageWait,
    actor: &str,
    now: i64,
) -> bool {
    let Ok(current) = state.board.work(&w::WorkId(work.into())) else {
        return false;
    };
    let sender_permitted = if let Some(sender) = state.personas.get(&wait.from) {
        work_exposure(state, work)
                .is_ok_and(|exposure| exposure_permitted(state, &exposure, &admission(sender, now)))
    } else {
        wait.from == state.work_meta[work].intake_operator
            && state.config.local_recipients.contains(&wait.from)
            && state.personas.get(actor).is_some_and(|recipient| {
                let mut a = admission(recipient, now);
                a.audience = BTreeSet::from([wait.from.clone()]);
                work_exposure(state, work)
                        .is_ok_and(|exposure| exposure_permitted(state, &exposure, &a))
            })
    };
    wait.active
        && sender_permitted
        && wait.actor == actor
        && matches!(current.phase, w::Phase::Open)
        && wait.key.epoch == current.version.epoch
        && wait.authority == current.mandate().authority
        && current.acceptance(&w::PersonaId(actor.into())).is_some()
        && state.personas.get(actor).is_some_and(|persona| {
            message_wait_exposure(state, work, wait).is_ok_and(|exposure| {
                exposure_permitted(state, &exposure, &admission(persona, now))
            })
        })
}

/// Filter message-driven opportunities without suppressing an authored deadline.
pub(crate) fn runtime_opportunity(
    state: &State,
    work: &w::WorkId,
    actor: &w::PersonaId,
    now: u64,
) -> Option<w::Opportunity> {
    let now_unix = i64::try_from(now).ok()?;
    if lifecycle::reason(state, &actor.0).is_some()
        || need_proposals::route_reason(state, &work.0, now_unix).is_some()
        || optional_activity::route_reason(state, &work.0, &actor.0, now_unix).is_some()
        || host_tools::require_settled(state, &actor.0, &work.0).is_err()
    {
        return None;
    }
    if state
        .personas
        .get(&actor.0)
        .is_some_and(|p| p.failed_attempt_hold.is_some()
            || launch::persona_birth::initialization_reason(p).is_some())
    {
        return None;
    }
    if state
        .personas
        .get(&actor.0)
        .and_then(|p| p.focus.get(&work.0))
        .is_some_and(|focus| {
            matches!(
                focus.continuation,
                Some(p::Continuation::ReconsiderAt { .. })
            ) && !focus.ordinary_continuation
                && !focus.explicit_resume_permit
        })
    {
        return None;
    }
    let mut opportunity = state.board.opportunity_for(work, actor, now)?;
    if let w::OpportunityCause::Event(key) = &opportunity.cause {
        let visible = |key: &w::EventKey| {
            state.work_meta[&work.0]
                .message_waits
                .values()
                .find(|wait| &wait.key == key)
                .is_none_or(|wait| message_wait_visible(state, &work.0, wait, &actor.0, now_unix))
        };
        if !visible(key) {
            // A now-hidden arrival must not mask another permitted member of
            // the same authored wait set. Neither Stop nor Pause has this route.
            if let Some(other) = state.board.waiting_event_keys(work, actor)
                .into_iter().find(visible)
            {
                opportunity.cause = w::OpportunityCause::Event(other);
            } else {
                let next = state.board.work(work).ok()?.participants.get(actor)?
                    .continuation.as_ref()?;
                if next.wait_deadline().is_some_and(|deadline| now >= deadline) {
                    opportunity.cause = w::OpportunityCause::Deadline;
                } else {
                    return None;
                }
            }
        }
    }
    Some(opportunity)
}

pub(super) fn invalidate_replaced_message_waits(state: &mut State, work: &str) -> Result<()> {
    let current = state.board.work(&w::WorkId(work.into()))?;
    for wait in state
        .work_meta
        .get_mut(work)
        .unwrap()
        .message_waits
        .values_mut()
    {
        let matching = current.participants.get(&w::PersonaId(wait.actor.clone()))
            .and_then(|participant| participant.continuation.as_ref())
            .is_some_and(|next| next.waits_for(&wait.key.dependency));
        // A global pause hides opportunities but does not erase their bindings.
        wait.active &= matches!(current.phase, w::Phase::Open | w::Phase::Paused { .. })
            && wait.key.epoch == current.version.epoch
            && wait.authority == current.mandate().authority
            && current
                .acceptance(&w::PersonaId(wait.actor.clone()))
                .is_some()
            && matching;
    }
    Ok(())
}

fn scheduler_bound(limit: usize) -> Result<()> {
    require(
        limit > 0,
        "scheduler page size must be positive",
    )
}

pub(super) fn active_invocations(state: &State) -> BTreeMap<String, String> {
    state
        .personas
        .iter()
        .filter_map(|(id, persona)| {
            persona
                .active_invocation
                .as_ref()
                .map(|call| (id.clone(), call.clone()))
        })
        .collect()
}

pub(super) fn continuation_permit(state: &State, actor: &str, work: &str, now: i64) -> bool {
    if lifecycle::reason(state, actor).is_some() { return false; }
    if host_tools::require_settled(state, actor, work).is_err() { return false; }
    if optional_activity::route_reason(state, work, actor, now).is_some() {
        return false;
    }
    if need_proposals::bound(state, work)
        && need_proposals::route_reason(state, work, now).is_some()
    {
        return false;
    }
    if state
        .personas
        .get(actor)
        .is_some_and(|p| p.active_invocation.is_some() || p.failed_attempt_hold.is_some())
    {
        return false;
    }
    let Some(focus) = state
        .personas
        .get(actor)
        .and_then(|persona| persona.focus.get(work))
    else {
        return false;
    };
    let Ok(current) = state.board.work(&w::WorkId(work.into())) else {
        return false;
    };
    let Some(participant) = current.participants.get(&w::PersonaId(actor.into())) else {
        return false;
    };
    focus.permit
        && (!matches!(
            participant.continuation,
            Some(w::Continuation::Ended { .. })
        ) || focus.explicit_resume_permit)
}

pub(super) fn ordinary_opportunity(state: &State, actor: &str, work: &str, now: i64) -> bool {
    let Some(persona) = state.personas.get(actor) else {
        return false;
    };
    let Some(focus) = persona.focus.get(work) else {
        return false;
    };
    focus.ordinary_continuation
        && matches!(
            focus.continuation,
            Some(
                p::Continuation::Immediate { .. }
                    | p::Continuation::Wait { .. }
                    | p::Continuation::ReconsiderAt { .. }
            )
        )
        && u64::try_from(now).ok().is_some_and(|time| {
            runtime_opportunity(
                state,
                &w::WorkId(work.into()),
                &w::PersonaId(actor.into()),
                time,
            )
            .is_some()
        })
}

pub(super) fn scheduler_entry(
    state: &State,
    work: w::WorkId,
    persona: w::PersonaId,
    opportunity: Option<w::Opportunity>,
    now: i64,
) -> Result<SchedulerConsideration> {
    let current = state.board.work(&work)?;
    let reason = if let Some(reason) = lifecycle::reason(state, &persona.0) {
        Some(reason)
    } else if let Some(reason) = optional_activity::route_reason(state, &work.0, &persona.0, now) {
        Some(reason)
    } else if let Some(reason) = need_proposals::route_reason(state, &work.0, now) {
        Some(reason)
    } else if host_tools::require_settled(state, &persona.0, &work.0).is_err() {
        Some("host command awaiting result publication")
    } else if opportunity.is_none() {
        None
    } else if let Some(actor) = state.personas.get(&persona.0) {
        if actor.failed_attempt_hold.is_some() {
            Some("failed attempt held pending separate exact operator resume")
        } else if let Some(reason) = launch::persona_birth::initialization_reason(actor) {
            Some(reason)
        } else if actor.active_invocation.is_some() {
            Some("active invocation requires completion or explicit recovery")
        } else if !actor.focus.get(&work.0).is_some_and(|focus| {
            focus.permit || ordinary_opportunity(state, &persona.0, &work.0, now)
        }) {
            Some("local stop, character fence, repair stop, or missing runtime continuation")
        } else if !state.work_meta.contains_key(&work.0) {
            Some("work metadata absent")
        } else {
            None
        }
    } else {
        Some("runtime persona absent")
    };
    let disposition = if let Some(reason) = reason {
        SchedulerDisposition::Blocked {
            reason: reason.into(),
        }
    } else if opportunity.is_none() {
        SchedulerDisposition::Ineligible
    } else {
        SchedulerDisposition::Queued
    };
    Ok(SchedulerConsideration {
        work,
        persona,
        version: current.version,
        cause: opportunity.map(|opportunity| opportunity.cause),
        at_unix: now,
        disposition,
    })
}

pub(super) fn scheduler_change(old: Option<&s::StoredObject>, state: &SchedulerState) -> Result<s::Change> {
    Ok(s::Change {
        expected_revision: old.map(|object| object.revision),
        object: s::StoredObject {
            id: SCHEDULER_ID.into(),
            revision: old.map_or(Ok(1), |object| increment(object.revision))?,
            kind: "runtime-ordinary-scheduler".into(),
            body: serde_json::to_value(state)?,
        },
        depends_on: Vec::new(),
    })
}

pub(super) fn check_local_dependency_capacity(state: &State, work: &str) -> Result<()> {
    check_local_dependency_additions(state, work, 1)
}

pub(super) fn check_local_dependency_additions(state: &State, work: &str, _additions: usize) -> Result<()> {
    require(state.work_meta.contains_key(work), "work metadata absent")
}

pub(super) fn check_work_authority(state: &State, binding: &WorkAuthority) -> Result<()> {
    identity(&binding.work)?;
    let current = state.board.work(&w::WorkId(binding.work.clone()))?;
    require(
        current.version == binding.version,
        "stale local event work binding",
    )?;
    require(
        current.mandate().authority == binding.authority,
        "local event authority mismatch",
    )
}

pub(super) fn local_dependency_exposure(
    state: &State,
    work: &str,
    dependency: &LocalDependency,
) -> Result<Exposure> {
    let mut exposure = work_exposure(state, work)?;
    exposure.sources.push(file_reference(&dependency.source)?);
    expanded_exposure(state, &exposure)
}

pub(super) fn local_dependency_visible(
    state: &State,
    work: &str,
    dependency: &LocalDependency,
    actor: &str,
    now: i64,
) -> bool {
    dependency.participants.contains(actor)
        && state.personas.get(actor).is_some_and(|persona| {
            local_dependency_exposure(state, work, dependency).is_ok_and(|exposure| {
                exposure_permitted(state, &exposure, &admission(persona, now))
            })
        })
}

pub(super) fn event_observation_id<'a>(
    state: &'a State,
    work: &str,
    actor: &str,
    key: &w::EventKey,
) -> Option<&'a String> {
    state
        .work_meta
        .get(work)
        .and_then(|meta| {
            meta.local_dependencies
                .values()
                .find(|dependency| &dependency.key == key)
        })
        .and_then(|dependency| dependency.event.as_ref())
        .and_then(|event| event.observations.get(actor))
        .or_else(|| local_evidence::pending_event_observation_id(state, work, actor, key))
        .or_else(|| {
            state
                .work_meta
                .get(work)?
                .message_waits
                .values()
                .find(|wait| &wait.key == key && wait.actor == actor)?
                .observation_id()
        })
}

pub(super) fn supplied_local_events(state: &State, prepared: &Prepared, now: i64) -> BTreeSet<w::EventKey> {
    state.work_meta[&prepared.request.work]
        .local_dependencies
        .values()
        .filter(|dependency| {
            dependency
                .event
                .as_ref()
                .and_then(|event| event.observations.get(&prepared.request.persona))
                .is_some_and(|id| prepared.supplied_observations.contains(id))
        })
        .map(|dependency| dependency.key.clone())
        .chain(local_evidence::supplied_pending_events(state, prepared))
        .chain(
            state.work_meta[&prepared.request.work]
                .message_waits
                .values()
                .filter(|wait| {
                    message_wait_visible(
                        state,
                        &prepared.request.work,
                        wait,
                        &prepared.request.persona,
                        now,
                    ) && wait
                        .observation_id()
                        .is_some_and(|id| prepared.supplied_observations.contains(id))
                })
                .map(|wait| wait.key.clone()),
        )
        .collect()
}

fn local_event_receipt(dependency: &LocalDependency, duplicate: bool) -> Result<LocalEventReceipt> {
    let event = dependency
        .event
        .as_ref()
        .ok_or_else(|| held("local event receipt absent"))?;
    Ok(LocalEventReceipt {
        id: event.id.clone(),
        dependency_id: dependency.id.clone(),
        duplicate,
        delivered_to: event.observations.keys().cloned().collect(),
        independent_authentication: false,
        external_subscription: false,
    })
}

impl Runtime {
    pub(super) fn load_scheduler(&mut self) -> Result<(Option<s::StoredObject>, SchedulerState)> {
        let object = self.store.read(SCHEDULER_ID)?;
        let state = match &object {
            Some(object) => {
                require(
                    object.kind == "runtime-ordinary-scheduler",
                    "scheduler object kind",
                )?;
                serde_json::from_value(object.body.clone())?
            }
            None => SchedulerState::default(),
        };
        Ok((object, state))
    }
    /// Operator-only live inspection. A queued entry is not a prepared decision.
    /// Reads spend the existing ordinary Store navigation allowance.
    pub fn scheduler_inspect(
        &mut self,
        request: SchedulerInspectRequest,
        now: i64,
    ) -> Result<SchedulerInspection> {
        scheduler_bound(request.max_entries)?;
        let time = u64::try_from(now).map_err(|_| invalid("negative scheduler time"))?;
        let (_, state) = self.load()?;
        let (_, scheduler) = self.load_scheduler()?;
        let queue = state
            .board
            .consideration_page(scheduler.after.as_ref(), request.max_entries)?
            .into_iter()
            .map(|(work, persona)| {
                let opportunity = runtime_opportunity(&state, &work, &persona, time);
                scheduler_entry(&state, work, persona, opportunity, now)
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(SchedulerInspection {
            scheduler,
            queue,
            active_invocations: active_invocations(&state),
            frozen: self.store.ledger()?.frozen,
            assumptions: SCHEDULER_ASSUMPTIONS.into(),
        })
    }
    /// Explicit, local, synthetic preparation only. No provider or adapter is
    /// constructed. At most one prepare attempt and one fresh admission occur.
    pub fn scheduler_prepare(
        &mut self,
        request: SchedulerPrepareRequest,
        now: i64,
    ) -> Result<SchedulerPrepareResult> {
        identity(&request.invocation_id)?;
        scheduler_bound(request.max_considerations)?;
        let time = u64::try_from(now).map_err(|_| invalid("negative scheduler time"))?;
        match self.store.invocation(&request.invocation_id) {
            Err(s::StoreError::Missing(_)) => (),
            Ok(_) => {
                return Err(held(
                    "scheduler requires a fresh invocation identity; no replay",
                ))
            }
            Err(error) => return Err(error.into()),
        }
        let (old, state) = self.load()?;
        let (scheduler_object, mut scheduler) = self.load_scheduler()?;
        // Scheduler journals also advance the global semantic epoch. Do not
        // invalidate an existing invocation merely to advance a bookkeeping cursor.
        if !active_invocations(&state).is_empty() {
            return Ok(SchedulerPrepareResult {
                scheduler,
                prepared: None,
                persisted: false,
                blocked: Some(
                    "global invocation lease active; no scheduler mutation or implicit recovery"
                        .into(),
                ),
            });
        }
        let page = state
            .board
            .consideration_page(scheduler.after.as_ref(), request.max_considerations)?;
        if page.is_empty() {
            return Ok(SchedulerPrepareResult {
                scheduler,
                prepared: None,
                persisted: false,
                blocked: None,
            });
        }
        scheduler.last.clear();
        for (work, persona) in page {
            // Evaluate only this bounded page entry using the board's existing
            // event/deadline/reconsideration semantics. The page already supplies
            // round-robin identity order; do not scan all eligible candidates.
            let opportunity = runtime_opportunity(&state, &work, &persona, time);
            let entry = scheduler_entry(&state, work.clone(), persona.clone(), opportunity, now)?;
            scheduler.after = Some((work.clone(), persona.clone()));
            scheduler.considered = increment(scheduler.considered)?;
            let queued = matches!(entry.disposition, SchedulerDisposition::Queued);
            scheduler.last.push(entry);
            if !queued {
                continue;
            }
            scheduler.last.last_mut().unwrap().disposition = SchedulerDisposition::Prepared {
                invocation_id: request.invocation_id.clone(),
            };
            let admission = SchedulerAdmission {
                expected_state: old.exact_ref()?,
                change: scheduler_change(scheduler_object.as_ref(), &scheduler)?,
            };
            let prepared = self.prepare_with_scheduler(
                PrepareRequest {
                    id: request.invocation_id.clone(),
                    persona: persona.0,
                    work: work.0,
                    profile: Profile::Synthetic,
                    mode: Mode::Ordinary,
                },
                now,
                |_| Ok(None),
                Some(admission),
            );
            match prepared {
                Ok(prepared) => {
                    return Ok(SchedulerPrepareResult {
                        scheduler,
                        prepared: Some(prepared),
                        persisted: true,
                        blocked: None,
                    })
                }
                Err(error) => {
                    scheduler.last.last_mut().unwrap().disposition =
                        SchedulerDisposition::Blocked {
                            reason: error.to_string(),
                        };
                    // No automatic retry or second feasibility attempt in this
                    // operation. Normal prepare may have retained a diagnostic
                    // and its navigation debit; retain that exact disposition.
                    break;
                }
            }
        }
        let (current, current_state) = self.load()?;
        require(
            active_invocations(&current_state).is_empty(),
            "concurrent invocation prevents scheduler journal; inspect current state",
        )?;
        let mut change = scheduler_change(scheduler_object.as_ref(), &scheduler)?;
        change.depends_on.push(current.exact_ref()?);
        self.store.compare_and_swap_batch(vec![change])?;
        Ok(SchedulerPrepareResult {
            scheduler,
            prepared: None,
            persisted: true,
            blocked: None,
        })
    }
    /// Register a one-shot, exact retained local source. This creates neither an
    /// external subscription nor authority for future revisions or effects.
    pub fn register_dependency(
        &mut self,
        operator: &str,
        request: RegisterDependencyRequest,
        now: i64,
    ) -> Result<LocalDependency> {
        identity(operator)?;
        identity(&request.id)?;
        require(now >= 0, "negative event time")?;
        require(
            !request.participants.is_empty(),
            "dependency requires participants",
        )?;
        let source = file_reference(&request.source)?;
        require(
            source.representation == f::Representation::Utf8
                && source.start.is_none()
                && source.end.is_none()
                && request
                    .source
                    .lifetime
                    .as_deref()
                    .is_none_or(|value| value == "work"),
            "dependency requires complete exact UTF-8 material with work lifetime",
        )?;
        let (old, mut state) = self.load()?;
        check_work_authority(&state, &request.binding)?;
        let current = state.board.work(&w::WorkId(request.binding.work.clone()))?;
        require(
            matches!(current.phase, w::Phase::Open),
            "dependency registration requires open work",
        )?;
        let bytes = serde_json::to_vec(&(
            "local-dependency-v1",
            &request.binding.work,
            current.version.epoch,
            &request.id,
            &request.source,
            &request.participants,
            &request.accountability,
            request.origin,
        ))?;
        let dependency = LocalDependency {
            id: request.id.clone(),
            revision: s::sha256_bytes(&bytes),
            key: w::EventKey {
                dependency: w::ExactRef::new(&request.id, 1, &bytes),
                epoch: current.version.epoch,
            },
            source: request.source,
            participants: request.participants,
            accountability: request.accountability,
            origin: request.origin,
            registered_by: operator.into(),
            event: None,
        };
        // Episode-bound source validation spends one existing bridge envelope
        // before assembly. Its work and episode debits share that reservation.
        let old = if need_proposals::bound(&state, &request.binding.work) {
            let hash = digest(&(
                "episode-dependency-registration-v1",
                operator,
                &dependency,
                now,
            ))?;
            std::sync::Arc::new(
                self.reserve_bridge_navigation(&old, &mut state, &request.binding.work, &hash)?.0,
            )
        } else {
            old
        };
        let current = state.board.work(&w::WorkId(request.binding.work.clone()))?;
        for participant in &dependency.participants {
            identity(participant)?;
            require(
                current
                    .participants
                    .contains_key(&w::PersonaId(participant.clone())),
                "dependency recipient is not a current work participant",
            )?;
            require(
                local_dependency_visible(
                    &state,
                    &request.binding.work,
                    &dependency,
                    participant,
                    now,
                ),
                "dependency source or work restrictions prohibit a participant",
            )?;
            let a = admission(&state.personas[participant], now);
            f::assemble(
                corpus(&state, &a)?.as_ref(),
                std::slice::from_ref(&source),
                &[],
                &[],
                &a,
                state.config.context_bytes,
                0,
                0,
            )?;
        }
        require(
            !local_evidence::has_pending_dependency(&state, &request.binding.work, &request.id),
            "dependency identity already belongs to a pending mock request",
        )?;
        let meta = &state.work_meta[&request.binding.work];
        require(
            !meta.message_waits.contains_key(&request.id),
            "dependency identity belongs to a message wait",
        )?;
        if let Some(existing) = meta.local_dependencies.get(&request.id) {
            require(
                existing.revision == dependency.revision,
                "dependency identity/content conflict",
            )?;
            return Ok(existing.clone());
        }
        check_local_dependency_capacity(&state, &request.binding.work)?;
        observe(
            &mut state,
            operator,
            &request.binding.work,
            w::RuntimeRight::Observation,
            w::RuntimeOperation::RegisterDependency(w::Dependency {
                key: dependency.key.clone(),
                accountability: dependency.accountability.clone(),
            }),
        )?;
        state
            .work_meta
            .get_mut(&request.binding.work)
            .unwrap()
            .local_dependencies
            .insert(request.id, dependency.clone());
        self.save(&old, &state)?;
        Ok(dependency)
    }
    /// Deliver actual locally supplied, retained evidence under the exact source
    /// registration. Origin labels are operator attribution, not authentication.
    pub fn deliver_local_event(
        &mut self,
        operator: &str,
        request: DeliverLocalEventRequest,
        now: i64,
    ) -> Result<LocalEventReceipt> {
        self.deliver_event(operator, request, now, None)
    }
    pub(super) fn deliver_event(
        &mut self,
        operator: &str,
        request: DeliverLocalEventRequest,
        now: i64,
        pending_ingestion: Option<String>,
    ) -> Result<LocalEventReceipt> {
        identity(operator)?;
        identity(&request.id)?;
        identity(&request.dependency_id)?;
        require(now >= 0, "negative event time")?;
        let request_hash = match &pending_ingestion {
            Some(id) => digest(&("pending-mock-event-v1", operator, &request, id))?,
            None => digest(&(operator, &request))?,
        };
        let (old, mut state) = self.load()?;
        let work_id = &request.binding.work;
        let mut dependency =
            local_evidence::delivery_dependency(&state, &request, pending_ingestion.as_deref())?;
        require(
            dependency.revision == request.binding_revision,
            "stale local dependency binding",
        )?;
        require(
            dependency.source == request.observation,
            "event cannot substitute or authorize a source",
        )?;
        if let Some(existing) = local_evidence::find_event_dependency(&state, work_id, &request.id)
        {
            require(
                existing.id == request.dependency_id
                    && existing.event.as_ref().unwrap().observation == request.observation,
                "event identity/content conflict",
            )?;
            if existing.event.as_ref().unwrap().request_hash.as_deref()
                != Some(request_hash.as_str())
            {
                require(
                    pending_ingestion.is_none(),
                    "pending mock replay requires the exact original delivery request",
                )?;
                check_work_authority(&state, &request.binding)?;
            }
            // Receipt-only replay creates no payload, wake, allocation or authority.
            // The exact-file interface retains its existing current-binding replay.
            return local_event_receipt(&existing, true);
        }
        check_work_authority(&state, &request.binding)?;
        let current = state.board.work(&w::WorkId(work_id.clone()))?;
        require(
            dependency.key.epoch == current.version.epoch,
            "dependency belongs to an obsolete work epoch",
        )?;
        require(
            matches!(current.phase, w::Phase::Open | w::Phase::Paused { .. }),
            "event work has ended",
        )?;
        require(
            dependency.event.is_none(),
            "one-shot dependency already has a different event",
        )?;
        let recipients = dependency
            .participants
            .iter()
            .filter(|actor| {
                current
                    .participants
                    .contains_key(&w::PersonaId((*actor).clone()))
                    && local_dependency_visible(&state, work_id, &dependency, actor, now)
            })
            .cloned()
            .collect::<Vec<_>>();
        require(
            !recipients.is_empty(),
            "no currently authorized event participant",
        )?;
        need_proposals::check_work(self, &state, work_id, now)?;
        let requested_navigation = state.config.navigation_per_call;
        let limits = need_proposals::take_navigation(
            &mut state,
            work_id,
            format!("local-event:{}:{}", old.revision, request_hash),
            requested_navigation,
            now,
        )?;
        let scanned_bytes = u64::try_from(limits.scanned_bytes)
            .map_err(|_| invalid("navigation reservation overflow"))?;
        let result_bytes = u64::try_from(limits.result_bytes)
            .map_err(|_| invalid("navigation reservation overflow"))?;
        let navigation_bytes = scanned_bytes
            .checked_add(result_bytes)
            .ok_or_else(|| invalid("navigation reservation overflow"))?;
        let attempt_hash = digest(&(
            "local-event-navigation-v1",
            &request_hash,
            now,
            &recipients,
            limits,
        ))?;
        // Admit the root envelope and durable work debit together before corpus
        // construction or payload reads. Initial admission failure rolls both
        // back; the preceding Store state read remains separately metered.
        // Once admitted, retain the full unmeasured root hold on read or final
        // persistence failure. Event state and wake still commit
        // together only after every recipient result is complete.
        let charged = state_object(&old, &state)?;
        self.store.trusted_host().reserve_runtime_navigation(
            &old.exact_ref()?,
            charged.clone(),
            &attempt_hash,
            navigation_bytes,
        )?;
        let old = charged;
        let mut navigation = f::NavigationBudget::new(limits);
        let reference = file_reference(&dependency.source)?;
        let exposure = local_dependency_exposure(&state, work_id, &dependency)?;
        let mut observations = BTreeMap::new();
        for actor in recipients {
            let a = admission(&state.personas[&actor], now);
            let bundle = corpus(&state, &a)?.read(
                &reference,
                &a,
                &mut navigation,
                limits.result_bytes,
            )?;
            let sources = bundle
                .entries
                .iter()
                .map(|entry| entry.reference.clone())
                .collect::<Vec<_>>();
            let id = composite_id("local-event", &[work_id, &request.id, &actor]);
            require(
                !state.observations.contains_key(&id),
                "event observation identity conflict",
            )?;
            let mut observation = Observation {
                id: id.clone(),
                actor: actor.clone(),
                work: work_id.clone(),
                invocation: None,
                kind: "local_dependency_event".into(),
                at_unix: now,
                payload: json!({"event_id":request.id,"dependency":dependency.key,
                    "origin":dependency.origin,"operator":operator,"result":bundle,
                    "independent_authentication":false,"external_subscription":false,
                    "selection_changed":false,"warning_authority":false}),
                sources,
                exposure: Some(exposure.clone()),
                qualified_roots: vec![reference.clone()],
                qualification_sources: None,
            };
            if let Some(ingestion_id) = &pending_ingestion {
                let ingested = &state.local_evidence.ingestions[ingestion_id];
                observation.payload["mock_result"] = json!({
                    "ingestion_id":ingestion_id,
                    "admitted_request":ingested.request.admitted_request,
                    "evidence":ingested.receipt.evidence,
                    "terminal_receipt":ingested.receipt.terminal_receipt,
                    "serialization":LOCAL_EVIDENCE_SERIALIZATION,
                    "synthetic":true,"goal_success":false
                });
            }
            state
                .personas
                .get_mut(&actor)
                .unwrap()
                .focus
                .get_mut(work_id)
                .ok_or_else(|| held("event participant focus absent"))?
                .pending_observations
                .push(id.clone());
            state.observations.insert(id.clone(), observation);
            observations.insert(actor, id);
        }
        let event = w::Event {
            key: dependency.key.clone(),
            observation: w::ExactRef::new(
                composite_id("local-event-evidence", &[work_id, &request.id]),
                1,
                &serde_json::to_vec(&(&request.observation, dependency.origin, operator, now))?,
            ),
        };
        observe(
            &mut state,
            operator,
            work_id,
            w::RuntimeRight::Observation,
            w::RuntimeOperation::EventFor {
                event,
                participants: observations.keys().cloned().map(w::PersonaId).collect(),
            },
        )?;
        dependency.event = Some(LocalEventRecord {
            id: request.id,
            request_hash: Some(request_hash),
            observation: request.observation,
            operator: operator.into(),
            at_unix: now,
            observations,
            navigation: serde_json::to_value(navigation.used())?,
        });
        let receipt = local_event_receipt(&dependency, false)?;
        local_evidence::persist_delivery(
            &mut state,
            work_id,
            request.dependency_id,
            dependency,
            pending_ingestion.as_deref(),
        )?;
        self.save(&old, &state)?;
        Ok(receipt)
    }
}
