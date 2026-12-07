//! Retire a completed rejected decision or a bound response-only provider
//! failure without creating a continuation or reconciling remote usage.
//! The foreground driver may then reconsider the retained invitation or
//! previously accepted continuation route.
use super::*;

/// The complete transport and the rejected local decision must describe the
/// same admission. Neither a failed process nor a response hash alone proves it.
fn complete_response(
    invocation: &s::InvocationRecord,
    prepared: &Prepared,
    evidence: &s::StoredObject,
    disposition: &str,
) -> Result<bool> {
    let id = &invocation.id;
    let reference = evidence.exact_ref()?;
    let receipt = &evidence.body["receipt"];
    let Some(body) = evidence.body["response_body"]["text"].as_str() else {
        return Ok(false);
    };
    let hash = s::sha256_bytes(body.as_bytes());
    Ok(evidence.kind == "runtime-terminal-transport"
        && reference.id == terminal_id(id)
        && reference.revision == 1
        && evidence.body["invocation_id"] == *id
        && evidence.body["prepare_hash"] == invocation.prepare_hash
        && evidence.body["prepared_epoch"] == prepared.epoch
        && evidence.body["prompt_sha256"] == prepared.prompt_sha256
        && receipt["kind"] == "provider_complete"
        && receipt["synthetic"] == false
        && receipt["completion_disposition"] == disposition
        && receipt["attempt"]["response_completed"] == true
        && receipt["attempt"]["stream_eof"] == true
        && prepared.provider_preparation.as_ref() == Some(&receipt["audit"])
        && receipt["audit"]["invocation_id"] == *id
        && receipt["audit"]["prompt_sha256"] == prepared.prompt_sha256
        && invocation.response_hash.as_deref() == Some(hash.as_str())
        && receipt["inner_sha256"].as_str()
            .or_else(|| receipt["transport_sha256"].as_str()) == Some(hash.as_str())
        && observability::adoption_error(invocation, evidence)?["status"] == "recorded")
}

/// A recorded runtime stop ends this local call without accepting a response
/// or granting another turn. The work or persona may already have been resumed
/// explicitly, so preserve current controls instead of rewriting them from the
/// older stop observation. Remote computation and charges remain unresolved.
fn runtime_stopped_response(
    invocation: &s::InvocationRecord,
    prepared: &Prepared,
    evidence: &s::StoredObject,
) -> Result<bool> {
    let receipt = &evidence.body["receipt"];
    let stop = &receipt["runtime_control_observation"];
    let retained_control = stop["kind"] == "runtime_stop_observed"
        && (stop["explicit_stop_observed"] == true
            || serde_json::from_value::<w::Phase>(stop["phase"].clone())
                .is_ok_and(|phase| !matches!(phase, w::Phase::Open)));
    let foreground_interrupt = stop["kind"] == "foreground_process_interrupted"
        && matches!(stop["signal"].as_str(), Some("SIGINT" | "SIGTERM"));
    let observed = (retained_control || foreground_interrupt)
        && stop["work"] == prepared.request.work
        && stop["persona"] == prepared.request.persona
        && stop["local_cancellation_requested"] == true;
    if !observed {
        return Ok(false);
    }
    if receipt["kind"] == "provider_prelaunch_rejection"
        && recoverable_failure(invocation, prepared, evidence)? == Some("provider_prelaunch_rejection")
    {
        return Ok(true);
    }
    if receipt["failure"] == "cancelled"
        && (failed_response_only_attempt(invocation, prepared, evidence, true)?
            || failed_response_only_attempt(invocation, prepared, evidence, false)?)
    {
        return Ok(true);
    }
    let Some(audit) = &prepared.provider_preparation else { return Ok(false) };
    Ok(complete_response(invocation, prepared, evidence, "cancelled")?
        && provider::response_only_request_matches(audit,
            &prepared.requested_model, &prepared.requested_effort, &prepared.prompt,
            prepared.reusable_prefix_bytes, &prepared.images, prepared.input_history.as_ref(), &prepared.output_schema))
}

/// The local transport returned a bound failure for a response-only request.
/// This proves neither the remote outcome nor measured provider usage.
/// No response or adopted Decision may have escaped this failed invocation.
fn failed_response_only_attempt(
    invocation: &s::InvocationRecord,
    prepared: &Prepared,
    evidence: &s::StoredObject,
    dispatched: bool,
) -> Result<bool> {
    let id = &invocation.id;
    let reference = evidence.exact_ref()?;
    let receipt = &evidence.body["receipt"];
    let attempt = &receipt["attempt_receipt"];
    let Some(audit) = &prepared.provider_preparation else { return Ok(false) };
    Ok(evidence.kind == "runtime-terminal-transport"
        && reference.id == terminal_id(id) && reference.revision == 1
        && evidence.body["invocation_id"] == *id
        && invocation.prepared_epoch == prepared.epoch
        && evidence.body["prepared_epoch"] == prepared.epoch
        && evidence.body["prompt_sha256"] == prepared.prompt_sha256
        && evidence.body.get("response_body").is_none()
        && receipt["kind"] == if dispatched { "provider_attempt_failed" } else { "provider_prelaunch_rejection" }
        && receipt["synthetic"] == false
        && receipt["dispatch_may_have_begun"] == dispatched
        && receipt["replay_authorized"] == false
        && attempt["dispatch_may_have_begun"] == dispatched
        && attempt["audit"] == *audit && audit["invocation_id"] == *id
        && provider::response_only_request_matches(audit,
            &prepared.requested_model, &prepared.requested_effort, &prepared.prompt,
            prepared.reusable_prefix_bytes, &prepared.images, prepared.input_history.as_ref(), &prepared.output_schema)
        && invocation.response_hash.is_none()
        && !invocation.history.iter().any(|row| matches!(row.status,
            s::ReceiptStatus::Responded | s::ReceiptStatus::Adopted))
        && invocation.history.last().is_some_and(|row| {
            row.subject == s::EntityId::Invocation(id.clone())
                && row.status == s::ReceiptStatus::Failed
                && row.evidence.as_ref() == Some(&reference)
        }))
}

/// A bound response-level report establishes terminal provider failure, distinct
/// from the local transport ending or the provider's charges being known.
fn terminal_provider_failure(
    invocation: &s::InvocationRecord,
    prepared: &Prepared,
    evidence: &s::StoredObject,
) -> Result<bool> {
    let receipt = &evidence.body["receipt"];
    let attempt = &receipt["attempt_receipt"];
    let diagnostic = &attempt["stream_diagnostic"];
    let terminal_report = match attempt["reported_terminal_status"].as_str() {
        Some("failed") => receipt["remote_outcome"] == "provider_reported_failed"
            && diagnostic["event_type"] == "response.failed"
            && diagnostic["rule"] == "provider_failed",
        Some("incomplete") => receipt["remote_outcome"] == "provider_reported_incomplete"
            && diagnostic["event_type"] == "response.incomplete"
            && diagnostic["rule"] == "provider_incomplete",
        _ => false,
    };
    Ok(terminal_report && receipt["failure"] == "remote_failure"
        && attempt["http_status"] == 200
        // A context rejection needs an actual projection change below; retrying
        // the same unsupported input is not useful terminal-failure recovery.
        && !matches!(diagnostic["remote_error_code"].as_str(),
            Some("context_length_exceeded" | "invalid_encrypted_content"))
        && attempt["response_completed"] == false
        && failed_response_only_attempt(invocation, prepared, evidence, true)?)
}

/// A network failure before response headers, or a lost or malformed stream,
/// may leave only the remote computation and its charges unknown. Its exact
/// wire request contained no provider-executed tools, and no local Decision was received
/// or adopted. Retiring this ended local lease can therefore preserve an
/// existing route without replaying any action. Explicit cancellation, refusal,
/// binding failures and unavailable configuration retain their distinct paths.
fn interrupted_response_only_attempt(
    invocation: &s::InvocationRecord,
    prepared: &Prepared,
    evidence: &s::StoredObject,
) -> Result<bool> {
    let receipt = &evidence.body["receipt"];
    let attempt = &receipt["attempt_receipt"];
    let diagnostic = &attempt["stream_diagnostic"];
    let stream_failure = matches!(receipt["failure"].as_str(),
        Some("network" | "protocol" | "content_type"))
        || (receipt["failure"] == "remote_failure"
            && diagnostic["event_type"] == "response.output_item.done"
            && diagnostic["rule"] == "message_incomplete");
    let remote_status = match attempt["reported_terminal_status"].as_str() {
        None => attempt["reported_terminal_status"].is_null()
            && receipt["remote_outcome"] == "unknown"
            && attempt["response_completed"] == false,
        Some("completed") => receipt["remote_outcome"] == "provider_reported_completed",
        _ => false,
    };
    // A failed post() can return before an HTTP response exists. The locally
    // ended, exactly bound response-only request is still recoverable; neither
    // a status code nor remote cancellation can be inferred from that failure.
    let before_headers = receipt["failure"] == "network"
        && attempt["http_status"].is_null()
        && attempt["stream_bytes_observed"] == 0
        && attempt["event_count"] == 0
        && attempt["reported_terminal_status"].is_null()
        && attempt["response_completed"] == false;
    Ok(stream_failure && remote_status
        && (attempt["http_status"] == 200 || before_headers)
        && failed_response_only_attempt(invocation, prepared, evidence, true)?)
}

fn non_retryable_http_diagnostic(diag: &Value) -> bool {
    if matches!(
        diag["error_type"].as_str(),
        Some(
            "insufficient_quota"
                | "authentication_error"
                | "permission_error"
                | "invalid_request_error"
                | "billing_error"
                | "request_too_large"
                | "not_found_error"
                | "exceed_context_size_error"
        )
    ) || matches!(
        diag["error_code"].as_str(),
        Some(
            "insufficient_quota"
                | "invalid_api_key"
                | "model_not_found"
                | "context_length_exceeded"
                | "exceed_context_size_error"
                | "unsupported_parameter"
                | "unknown_parameter"
                | "invalid_value"
                | "invalid_encrypted_content"
        )
    ) {
        return true;
    }
    diag["message"].as_str().is_some_and(|msg| {
        let lower = msg.to_ascii_lowercase();
        lower.contains("free-models-per-day")
            || lower.contains("per-day")
            || lower.contains("insufficient credits")
    })
}

/// A complete temporary service-error response ends the local HTTP attempt,
/// even though it reports no inference outcome or usage. The exact request
/// contained no provider-executed tools and yielded no local Decision or action intent.
/// Authentication, request configuration and provider quota errors are separate.
fn temporary_http_response_only_failure(
    invocation: &s::InvocationRecord,
    prepared: &Prepared,
    evidence: &s::StoredObject,
) -> Result<bool> {
    let receipt = &evidence.body["receipt"];
    let attempt = &receipt["attempt_receipt"];
    let status = attempt["http_status"].as_u64();
    let http_diag = &attempt["http_diagnostic"];
    let body_ok = if status == Some(429) {
        http_diag["body_complete"] == true && !non_retryable_http_diagnostic(http_diag)
    } else {
        http_diag["body_complete"] != true || !non_retryable_http_diagnostic(http_diag)
    };
    Ok(matches!(
        status,
        Some(408 | 429 | 500 | 502..=504 | 520..=526 | 529 | 530)
    )
        && receipt["failure"] == "http_status"
        && receipt["remote_outcome"] == "unknown"
        && body_ok
        && attempt["response_completed"] == false
        && attempt["reported_terminal_status"].is_null()
        && attempt["stream_bytes_observed"] == 0
        && attempt["event_count"] == 0
        && failed_response_only_attempt(invocation, prepared, evidence, true)?)
}

/// A streamed service error can end an HTTP 200 transport without a response
/// terminal event. Retire only this bound, locally failed response-only lease;
/// the original remote outcome and charges remain unknown.
fn temporary_stream_response_only_failure(
    invocation: &s::InvocationRecord,
    prepared: &Prepared,
    evidence: &s::StoredObject,
) -> Result<bool> {
    let receipt = &evidence.body["receipt"];
    let attempt = &receipt["attempt_receipt"];
    let diagnostic = &attempt["stream_diagnostic"];
    let transient_error = matches!(
        diagnostic["remote_error_code"].as_str(),
        Some("server_error" | "server_is_overloaded" | "rate_limit_exceeded" | "slow_down")
    ) || matches!(
        diagnostic["remote_error_type"].as_str(),
        Some(
            "service_unavailable_error"
                | "server_error"
                | "rate_limit_error"
                | "overloaded_error"
                | "api_error"
        )
    );
    let not_quota_or_non_retryable = diagnostic["remote_error_code"].as_str()
        != Some("insufficient_quota")
        && diagnostic["remote_error_type"].as_str() != Some("insufficient_quota")
        && !non_retryable_http_diagnostic(&attempt["stream_error_diagnostic"]);
    Ok(receipt["failure"] == "remote_failure"
        && receipt["remote_outcome"] == "unknown"
        && attempt["http_status"] == 200
        && attempt["response_completed"] == false
        && attempt["reported_terminal_status"].is_null()
        && diagnostic["stage"] == "event"
        && matches!(diagnostic["event_type"].as_str(), Some("error" | "response.error"))
        && matches!(
            diagnostic["rule"].as_str(),
            Some("provider_error" | "remote_or_unsupported_output")
        )
        && transient_error
        && not_quota_or_non_retryable
        && failed_response_only_attempt(invocation, prepared, evidence, true)?)
}

/// An explicit provider context rejection can change delivery of still-pending
/// host text to exact references. No guessed provider limit or failed-output
/// instruction is used, and the complete original request remains retained.
fn provider_context_failure(
    invocation: &s::InvocationRecord,
    prepared: &Prepared,
    evidence: &s::StoredObject,
) -> Result<Option<provider_context_recovery::Pending>> {
    let receipt = &evidence.body["receipt"];
    let attempt = &receipt["attempt_receipt"];
    let stream = &attempt["stream_diagnostic"];
    let http = &attempt["http_diagnostic"];
    let input_text_length = provider::input_text_length_rejected(http);
    let context_length = stream["remote_error_code"] == "context_length_exceeded"
        || http["error_code"] == "context_length_exceeded" || input_text_length;
    let supported = |code: &Value| code == "context_length_exceeded"
        || (prepared.input_history.is_some() && code == "invalid_encrypted_content");
    let observed = (attempt["http_status"] == 200 && receipt["failure"] == "remote_failure"
        && matches!(stream["event_type"].as_str(), Some("error" | "response.failed" | "response.incomplete"))
        && supported(&stream["remote_error_code"]))
        || (attempt["http_status"] == 400 && receipt["failure"] == "http_status"
            && http["body_complete"] == true
            && (supported(&http["error_code"]) || input_text_length));
    if !observed || attempt["response_completed"] != false
        || !failed_response_only_attempt(invocation, prepared, evidence, true)?
    {
        return Ok(None);
    }
    provider_context_recovery::candidate(prepared, evidence, context_length)
}

/// Classify a bound local failure for explicit resumption. A recoverable local
/// lease does not establish a remote outcome or resolve unknown charges.
pub(super) fn recoverable_failure(
    invocation: &s::InvocationRecord,
    prepared: &Prepared,
    evidence: &s::StoredObject,
) -> Result<Option<&'static str>> {
    if invocation.state != s::InvocationState::Failed
        || invocation.expired_at_epoch.is_some()
        || invocation.reconciliation.is_some()
        || prepared.request.id != invocation.id
        || prepared.request.profile != Profile::Direct
    {
        return Ok(None);
    }
    if complete_response(invocation, prepared, evidence, "ready")? {
        return Ok(Some("complete_response_rejected"));
    }
    if provider_context_failure(invocation, prepared, evidence)?.is_some() {
        return Ok(Some("provider_context_rejection"));
    }
    if terminal_provider_failure(invocation, prepared, evidence)? {
        return Ok(Some("provider_terminal_failure"));
    }
    if interrupted_response_only_attempt(invocation, prepared, evidence)? {
        return Ok(Some("response_only_transport_failure"));
    }
    if temporary_http_response_only_failure(invocation, prepared, evidence)? {
        return Ok(Some("response_only_http_failure"));
    }
    if temporary_stream_response_only_failure(invocation, prepared, evidence)? {
        return Ok(Some("response_only_service_error"));
    }
    let reference = evidence.exact_ref()?;
    let receipt = &evidence.body["receipt"];
    // Runtime authorization can reject before dispatch is requested. The
    // provider boundary can also report that dispatch never began. A locally
    // failed dispatch outside the response-only cases above stays unresolved.
    let no_launch = (receipt["stage"] == "runtime_authorization" && receipt["launched"] == false)
        || receipt["dispatch_may_have_begun"] == false;
    let prelaunch = evidence.kind == "runtime-terminal-transport"
        && reference.id == terminal_id(&invocation.id)
        && reference.revision == 1
        && evidence.body["invocation_id"] == invocation.id
        && evidence.body["prepared_epoch"] == prepared.epoch
        && evidence.body["prompt_sha256"] == prepared.prompt_sha256
        && receipt["kind"] == "provider_prelaunch_rejection"
        && receipt["synthetic"] == false
        && no_launch
        && invocation.response_hash.is_none()
        && invocation.history.iter().any(|row| {
            row.subject == s::EntityId::Invocation(invocation.id.clone())
                && row.status == s::ReceiptStatus::Failed
                && row.evidence.as_ref() == Some(&reference)
        });
    Ok(prelaunch.then_some("provider_prelaunch_rejection"))
}

/// Shared by the foreground retirement and its read-only launcher candidate.
/// This recognizes an existing route; it grants no resumption permission.
pub(super) fn retained_route(state: &State, prepared: &Prepared) -> Option<&'static str> {
    if prepared.request.mode != Mode::Ordinary || prepared.request.profile != Profile::Direct {
        return None;
    }
    let persona = state.personas.get(&prepared.request.persona)?;
    let focus = persona.focus.get(&prepared.request.work)?;
    if persona.active_invocation.as_deref() != Some(prepared.request.id.as_str())
        || persona.owner_epoch != prepared.owner_epoch
        || persona.admission_serial != prepared.admission_serial
        || persona.failed_attempt_hold.is_some()
    {
        return None;
    }
    if prepared.explicit_resume_at_admission && focus.permit && focus.explicit_resume_permit {
        return Some("explicit_reconsideration");
    }
    let initial_invitation = focus.permit && !focus.explicit_resume_permit
        && !prepared.explicit_resume_at_admission
        && focus.continuation.is_none() && focus.authored_continuation.is_none()
        && !focus.ordinary_continuation;
    if initial_invitation {
        return Some("initial_invitation");
    }
    focus.authored_continuation.as_ref().filter(|authored| {
        focus.ordinary_continuation
            && focus.continuation.as_ref() == Some(&authored.value)
            && (matches!(authored.value, p::Continuation::Immediate { .. } | p::Continuation::Wait { .. })
                || (matches!(authored.value, p::Continuation::ReconsiderAt { .. })
                    && prepared.reconsideration_interface.as_deref() == Some(RECONSIDERATION_INTERFACE)))
    }).map(|_| "accepted_continuation")
}

/// Preserve the same actual failure and correction on both explicit resume
/// paths. This stages observations only; the caller commits them with resumption.
pub(super) fn record_explicit_recovery(
    state: &mut State,
    operator: &str,
    invocation: &s::InvocationRecord,
    prepared: &Prepared,
    evidence: &s::StoredObject,
    now: i64,
) -> Result<()> {
    if let Some(pending) = provider_context_failure(invocation, prepared, evidence)? {
        provider_context_recovery::stage(state, prepared, pending)?;
    }
    let id = &invocation.id;
    let actor = &prepared.request.persona;
    let work = &prepared.request.work;
    let observation_id = composite_id("terminal-recovery", &[id]);
    require(!state.observations.contains_key(&observation_id), "recovery observation identity conflict")?;
    state.observations.insert(observation_id.clone(), Observation {
        id: observation_id.clone(), actor: actor.clone(), work: work.clone(),
        invocation: Some(id.clone()), kind: "terminal_recovery".into(), at_unix: now,
        payload: json!({"terminal":terminal_diagnostic(&evidence.body),"terminal_evidence":evidence.exact_ref()?,
            "disposition":{"state":invocation.state,"adoption_error":observability::adoption_error(invocation, evidence)?},
            "acknowledged_by":operator,"replay_authorized":false}),
        sources: prepared.sources.clone(), exposure: failure_recovery_exposure(invocation, evidence, prepared)?,
        qualified_roots: Vec::new(), qualification_sources: None,
    });
    state.personas.get_mut(actor).ok_or_else(|| held("persona absent"))?.focus.get_mut(work)
        .ok_or_else(|| held("work focus absent"))?.pending_observations.push(observation_id);
    if let Some(correction) = recovery_correction_observation(invocation, evidence, prepared, now)? {
        let correction_id = correction.id.clone();
        require(!state.observations.contains_key(&correction_id), "recovery correction observation identity conflict")?;
        state.observations.insert(correction_id.clone(), correction);
        state.personas.get_mut(actor).unwrap().focus.get_mut(work).unwrap()
            .pending_observations.push(correction_id);
    }
    Ok(())
}

pub(super) fn active_invocations_for_work(state: &State, work: &str) -> Result<BTreeSet<String>> {
    Ok(state.board.work(&w::WorkId(work.into()))?.participants.keys()
        .filter_map(|actor| state.personas.get(&actor.0)?.active_invocation.clone())
        .collect())
}

impl Runtime {
    /// Revisit retained completed rejections and bound provider failures at a
    /// quiescent foreground boundary.
    /// A previous session can have ended before its lease became retireable.
    /// Snapshot candidates only select work to inspect; each retirement still
    /// validates the current invocation and runtime state before changing it.
    pub(super) fn retire_ready_rejected_continuations(
        &mut self, work: &str, calls: BTreeSet<String>, now: i64, owner: &s::ExecutionOwner,
    ) -> Result<()> {
        for id in calls {
            let invocation = match self.store.trusted_host().invocation(&id) {
                Ok(invocation) => invocation,
                Err(s::StoreError::Missing(_)) => continue,
                Err(error) => return Err(error.into()),
            };
            if invocation.state == s::InvocationState::Failed
                && decode_prepared(&invocation)?.request.work == work
            {
                self.retire_rejected_continuation(&id, now)?;
            } else if invocation.state == s::InvocationState::Uncertain
                && decode_prepared(&invocation)?.request.work == work
            {
                self.retire_orphaned_continuation(&id, now, owner, None)?;
            }
        }
        Ok(())
    }

    pub(super) fn retire_rejected_continuation(&mut self, id: &str, now: i64) -> Result<bool> {
        self.retire_rejected_continuation_owned(id, now, &BTreeSet::new())
    }

    /// Retire only this ended local lease while the foreground coordinator
    /// retains the exact other direct-call futures. Their decisions, ownership
    /// and continuations are untouched; structural recovery still waits for
    /// its existing quiescent boundary.
    pub(super) fn retire_rejected_continuation_owned(
        &mut self, id: &str, now: i64, owned: &BTreeSet<String>,
    ) -> Result<bool> {
        let invocation = self.store.trusted_host().invocation(id)?;
        if invocation.state != s::InvocationState::Failed
            || invocation.expired_at_epoch.is_some()
            || invocation.reconciliation.is_some()
        {
            return Ok(false);
        }
        let prepared = decode_prepared(&invocation)?;
        if prepared.request.id != id
            || prepared.request.profile != Profile::Direct
        {
            return Ok(false);
        }
        let (head, mut state) = self.load()?;
        if launch::task_amendment::retire_completed(self, &invocation, &prepared, &head, &state, now)? {
            return Ok(true);
        }
        let actor = &prepared.request.persona;
        let work = &prepared.request.work;
        let Some(persona) = state.personas.get(actor) else {
            return Ok(false);
        };
        let Some(focus) = persona.focus.get(work) else {
            return Ok(false);
        };
        if persona.active_invocation.as_deref() != Some(id)
            || persona.owner_epoch != prepared.owner_epoch
            || persona.admission_serial != prepared.admission_serial
            || persona.failed_attempt_hold.is_some()
        {
            return Ok(false);
        }
        let evidence = self.terminal_evidence(id)?;
        // A stop can win before the transport monitor starts. A bound no-launch
        // failure and current or post-admission stop also permit local cleanup;
        // preserve both the original terminal and the current control state.
        let no_launch = evidence.body["receipt"]["kind"] == "provider_prelaunch_rejection"
            && recoverable_failure(&invocation, &prepared, &evidence)? == Some("provider_prelaunch_rejection");
        // A completed transport can beat the stop monitor, then lose local
        // adoption to a pause. Its receipt correctly says "ready", not
        // "cancelled". Observe the actual retained control now so cleanup does
        // not require resuming paused work merely to release a rejected call.
        let complete_rejection = complete_response(&invocation, &prepared, &evidence, "ready")?;
        let current_stop = if no_launch || complete_rejection {
            provider_calls::state_stop(&state, head.revision,
                prepared.runtime_control_event_cursor.unwrap_or(state.operator_events.len()),
                &prepared.request)?
                .map(|mut observation| {
                    observation["kind"] = json!(if no_launch {
                        "runtime_prelaunch_stop_observed"
                    } else {
                        "runtime_completed_rejection_stop_observed"
                    });
                    observation["local_cancellation_requested"] = json!(false);
                    observation["dispatch_never_began"] = json!(no_launch);
                    observation["complete_response_rejected"] = json!(complete_rejection);
                    observation
                })
        } else {
            None
        };
        let stopped = current_stop.is_some()
            || runtime_stopped_response(&invocation, &prepared, &evidence)?;
        let retained_route = if stopped {
            "runtime_stop_observed"
        } else if let Some(route) = retained_route(&state, &prepared) {
            route
        } else {
            return Ok(false);
        };
        // Keep every route flag and authored disposition unchanged. In particular,
        // a completed reconsideration, Stop or Pause cannot acquire another
        // admission merely because the last response was invalid. An unfinished
        // v2 timed reconsideration retains its route through a failed attempt;
        // a continuation already consumed under an earlier contract stays spent.
        if !self.invocation_leases_owned(&state, owned)?
            || (!stopped && !state
                .board
                .work(&w::WorkId(work.clone()))
                .is_ok_and(|w| matches!(w.phase, w::Phase::Open)))
        {
            return Ok(false);
        }
        let continuation_invocation = focus.authored_continuation.as_ref().map(|authored| authored.invocation.clone());
        let reference = evidence.exact_ref()?;
        let adoption_error = observability::adoption_error(&invocation, &evidence)?;
        let context_recovery = provider_context_failure(&invocation, &prepared, &evidence)?;
        let failure_kind = if stopped && no_launch {
            "runtime_stopped_prelaunch"
        } else if current_stop.is_some() && complete_rejection {
            "runtime_stopped_completed_rejection"
        } else if stopped {
            "runtime_stopped_response"
        } else if complete_response(&invocation, &prepared, &evidence, "ready")? {
            "complete_response_rejected"
        } else if context_recovery.is_some() {
            "provider_context_rejection"
        } else if terminal_provider_failure(&invocation, &prepared, &evidence)? {
            "provider_terminal_failure"
        } else if interrupted_response_only_attempt(&invocation, &prepared, &evidence)? {
            "response_only_transport_failure"
        } else if temporary_http_response_only_failure(&invocation, &prepared, &evidence)? {
            "response_only_http_failure"
        } else if temporary_stream_response_only_failure(&invocation, &prepared, &evidence)? {
            "response_only_service_error"
        } else {
            return Ok(false);
        };
        if let Some(pending) = context_recovery {
            provider_context_recovery::stage(&mut state, &prepared, pending)?;
        }
        // Unknown diagnostic lineage stays unknown. It does not invalidate the
        // exact retained failure or the prior authored route.
        let exposure = failure_recovery_exposure(&invocation, &evidence, &prepared)?;
        let failure_lineage = if exposure.is_some() { "retained" } else { "unknown" };
        let observation_id = composite_id("terminal-recovery", &[id]);
        require(
            !state.observations.contains_key(&observation_id),
            "rejection observation identity conflict",
        )?;
        state.observations.insert(observation_id.clone(), Observation {
            id: observation_id.clone(), actor: actor.clone(), work: work.clone(),
            invocation: Some(id.into()), kind: "terminal_recovery".into(), at_unix: now,
            payload: json!({
                "terminal":terminal_diagnostic(&evidence.body),"terminal_evidence":reference,
                "disposition":{"state":invocation.state,"adoption_error":adoption_error},
                "observed_by":"foreground_runtime","continuation_invocation":continuation_invocation,
                "retained_route":retained_route,"failure_kind":failure_kind,
                "current_stop_observation":current_stop,
                "continuation_changed":false,"replay_authorized":false,
                "remote_outcome_reconciled":false,
                "failure_lineage":failure_lineage
            }),
            sources: prepared.sources.clone(), exposure,
            qualified_roots: Vec::new(), qualification_sources: None,
        });
        let mut observations = vec![observation_id];
        if let Some(correction) =
            recovery_correction_observation(&invocation, &evidence, &prepared, now)?
        {
            require(
                !state.observations.contains_key(&correction.id),
                "rejection correction identity conflict",
            )?;
            observations.push(correction.id.clone());
            state.observations.insert(correction.id.clone(), correction);
        }
        let persona = state.personas.get_mut(actor).unwrap();
        persona.active_invocation = None;
        persona.owner_epoch = increment(persona.owner_epoch)?;
        persona
            .focus
            .get_mut(work)
            .unwrap()
            .pending_observations
            .extend(observations);
        state.operator_events.push(json!({
            "kind":match failure_kind {
                "runtime_stopped_prelaunch" => "runtime_stopped_prelaunch_lease_retired",
                "runtime_stopped_response" => "runtime_stopped_response_lease_retired",
                "runtime_stopped_completed_rejection" => "runtime_stopped_completed_rejection_lease_retired",
                "provider_terminal_failure" => "terminal_provider_failure_lease_retired",
                "response_only_transport_failure" => "response_only_transport_failure_lease_retired",
                "response_only_http_failure" => "response_only_http_failure_lease_retired",
                "response_only_service_error" => "response_only_service_error_lease_retired",
                "provider_context_rejection" => "provider_context_rejection_lease_retired",
                _ => "completed_rejection_lease_retired",
            },
            "persona":actor,"work":work,
            "invocation":id,"terminal_evidence":reference,
            "continuation_invocation":continuation_invocation,"continuation_changed":false,
            "retained_route":retained_route,"failure_kind":failure_kind,
            "new_permission_granted":false,"budget_reset":false,"replay_authorized":false,
            "remote_outcome_reconciled":false,
            "failure_lineage":failure_lineage
        }));
        self.store
            .trusted_host()
            .commit_runtime_rejected_continuation_owned(
                &head.exact_ref()?,
                state_object(&head, &state)?,
                &invocation,
                &reference,
                owned,
            )?;
        Ok(true)
    }
}
