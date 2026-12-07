//! Fresh inference after an observed transport or temporary service failure. This never retries an
//! external operation or adopts an incomplete provider response.
use super::{failure, now, store, Result};
use crate::provider::{Failure, ProviderError, ReportedTerminalStatus};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};

fn temporary_overload(d: &crate::provider::StreamDiagnostic) -> bool {
    if d.rule == "local_llm_error" {
        return d.stage == "event"
            && d.event_type == Some("error")
            && d.remote_error_type == Some("server_error")
            && d.remote_error_code.is_none_or(|code| {
                matches!(
                    code,
                    "server_is_overloaded" | "server_error" | "rate_limit_exceeded" | "slow_down"
                )
            });
    }
    d.stage == "event"
        && matches!(
            d.event_type,
            Some("error" | "response.error" | "response.failed")
        )
        && matches!(
            d.rule,
            "provider_error" | "provider_failed" | "remote_or_unsupported_output"
        )
        && d.remote_error_code != Some("insufficient_quota")
        && d.remote_error_type != Some("insufficient_quota")
        && (matches!(
            d.remote_error_code,
            Some("server_is_overloaded" | "server_error" | "rate_limit_exceeded" | "slow_down")
        ) || matches!(
            d.remote_error_type,
            Some(
                "service_unavailable_error"
                    | "server_error"
                    | "rate_limit_error"
                    | "overloaded_error"
                    | "api_error"
            )
        ))
}

fn premature_stream_eof(d: &crate::provider::StreamDiagnostic) -> bool {
    d.stage == "stream_eof" && d.rule == "eof_unfinished_or_uncompleted"
}

fn non_retryable_http_error(d: &crate::provider::HttpErrorDiagnostic) -> bool {
    matches!(
        d.error_type,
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
        d.error_code,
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
    )
}


pub fn scheduled(db: &Connection, invocation: &str) -> Result<Option<Value>> {
    let digest: Option<String> = db.query_row(
        "SELECT digest FROM events WHERE invocation=?1 AND kind='inference_recovery_scheduled' ORDER BY seq DESC LIMIT 1",
        [invocation], |row| row.get(0),
    ).optional()?;
    digest.map(|digest| store::object(db, &digest)).transpose()
}

/// A later invocation supersedes this scheduling observation. It does not erase
/// the failed attempt, its usage, or the original recovery event.
pub fn pending(db: &Connection, actor: &str) -> Result<Option<Value>> {
    let latest: Option<(String, String)> = db.query_row(
        "SELECT id,state FROM invocations WHERE actor=?1 AND id NOT LIKE 'appr-%' AND id NOT LIKE 'probe-%' AND state NOT GLOB 'probe_*' ORDER BY rowid DESC LIMIT 1",
        [actor], |row| Ok((row.get(0)?, row.get(1)?)),
    ).optional()?;
    match latest {
        Some((invocation, state)) if state == "provider_failed" => scheduled(db, &invocation),
        _ => Ok(None),
    }
}

/// Latest event seq representing an operator intervention for `(work, actor)`:
/// an explicit resume/user message/amendment/acceptance targeting `actor` or `*`
/// in `work`, or a non-runtime `control_changed` to `running` targeting `actor`
/// or `*` in `work` (or global `work = ''`).
pub(in crate::neural) fn operator_reset_seq(
    db: &Connection,
    work: &str,
    actor: &str,
) -> Result<i64> {
    Ok(db.query_row(
        "SELECT COALESCE(MAX(e.seq), 0)
         FROM events e
         JOIN objects o ON o.digest = e.digest
         WHERE (
           e.work = ?1
           AND e.target IN (?2, '*')
           AND e.kind IN ('explicit_resume', 'user_message', 'requirements_amended', 'user_acceptance')
         ) OR (
           e.kind = 'control_changed'
           AND (e.work = ?1 OR e.work = '')
           AND e.target IN (?2, '*')
           AND e.actor != 'runtime'
           AND json_valid(CAST(o.bytes AS TEXT))
           AND json_extract(CAST(o.bytes AS TEXT), '$.state') = 'running'
         )",
        params![work, actor],
        |row| row.get(0),
    )?)
}

/// If the latest non-probe invocation for `(work, actor)` was rejected with a
/// still-future backoff `not_before_unix` (and no subsequent operator reset
/// event occurred), return `Some(not_before_unix)`.
pub(in crate::neural) fn pending_rejection(
    db: &Connection,
    work: &str,
    actor: &str,
) -> Result<Option<i64>> {
    let latest: Option<(String, String)> = db
        .query_row(
            "SELECT id, state FROM invocations
             WHERE work=?1 AND actor=?2
               AND id NOT LIKE 'appr-%' AND id NOT LIKE 'probe-%'
               AND state NOT GLOB 'probe_*'
             ORDER BY rowid DESC LIMIT 1",
            params![work, actor],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    let Some((invocation, state)) = latest else {
        return Ok(None);
    };
    if state != "rejected" {
        return Ok(None);
    }
    let Some((seq, digest)): Option<(i64, String)> = db
        .query_row(
            "SELECT seq, digest FROM events
             WHERE invocation=?1 AND kind='decision_rejected'
             ORDER BY seq DESC LIMIT 1",
            [&invocation],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?
    else {
        return Ok(None);
    };
    let body: Value = store::object(db, &digest)?;
    let Some(not_before) = body["not_before_unix"].as_i64() else {
        return Ok(None);
    };
    if now() >= not_before {
        return Ok(None);
    }
    if operator_reset_seq(db, work, actor)? > seq {
        return Ok(None);
    }
    Ok(Some(not_before))
}

/// Called in the transaction that retains the failed attempt. Only an ordinary
/// decision with no complete response qualifies. Authentication, provider refusals,
/// malformed streams, binding errors, cancellation and probes keep their own
/// dispositions. Remote termination and absence of charges are never inferred.
pub fn schedule(
    db: &Connection,
    work: &str,
    actor: &str,
    invocation: &str,
    receipt_reference: &str,
    error: &ProviderError,
    probe: bool,
) -> Result<bool> {
    let ProviderError::Attempt { failure: kind, receipt } = error else {
        return Ok(false);
    };
    if probe || receipt.response_completed {
        return Ok(false);
    }
    let is_temporary_overload = receipt
        .stream_diagnostic
        .as_ref()
        .is_some_and(temporary_overload)
        && !receipt
            .stream_error_diagnostic
            .as_ref()
            .is_some_and(non_retryable_http_error);
    let transient_terminal_failed = matches!(
        receipt.reported_terminal_status,
        Some(ReportedTerminalStatus::Failed)
    ) && matches!(kind, Failure::RemoteFailure)
        && receipt.http_status == Some(200)
        && is_temporary_overload;
    if receipt.reported_terminal_status.is_some() && !transient_terminal_failed {
        return Ok(false);
    }
    let cause = match (kind, receipt.http_status) {
        (
            Failure::Network | Failure::Timeout,
            None | Some(200 | 408 | 429 | 500 | 502..=504 | 520..=526 | 529 | 530),
        ) if !receipt
            .http_diagnostic
            .as_ref()
            .is_some_and(non_retryable_http_error) =>
        {
            "network"
        }
        // An upstream proxy/gateway or local LLM server can close an established
        // HTTP 200 SSE stream with a clean TCP FIN before response completion.
        // Treat that premature EOF identically to a mid-stream transport drop
        // (zero response adopted).
        (Failure::Protocol, Some(200))
            if receipt.stream_eof
                && receipt
                    .stream_diagnostic
                    .as_ref()
                    .is_some_and(premature_stream_eof) =>
        {
            "network"
        }
        // An established SSE stream can explicitly reject a request because
        // the service is overloaded, rate-limited, or encountering a transient
        // server error (via standalone error or response.failed). Quota,
        // authentication, context-size, and request errors keep their disposition.
        (Failure::RemoteFailure, Some(200)) if is_temporary_overload => {
            "provider_overload"
        }
        // Transient HTTP 429 rate limits before any stream event, excluding
        // quota exhaustion, authentication, permission, and invalid-request errors.
        (Failure::HttpStatus, Some(429))
            if receipt.event_count == 0
                && receipt
                    .http_diagnostic
                    .as_ref()
                    .is_none_or(|d| d.body_complete && !non_retryable_http_error(d)) =>
        {
            "rate_limit"
        }
        // A proxy or upstream can return a non-JSON error page or a structured
        // temporary server/unavailable/overloaded JSON error (including HTTP 408,
        // 529, and Cloudflare 520-526/530 payloads) before any SSE event arrives.
        // Exclude explicit quota, auth, permission, and request errors.
        (Failure::HttpStatus, Some(408 | 500 | 502..=504 | 520..=526 | 529 | 530))
            if receipt.event_count == 0
                && receipt
                    .http_diagnostic
                    .as_ref()
                    .is_none_or(|d| d.body_complete && !non_retryable_http_error(d)) =>
        {
            "gateway_http"
        }
        _ => return Ok(false),
    };
    let digest = receipt_reference.strip_prefix("object:").ok_or_else(||failure("Expected exact failed receipt"))?;
    let untouched: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM invocations WHERE id=?1 AND work=?2 AND actor=?3 AND receipt=?4 AND state='provider_failed' AND response IS NULL)
          AND NOT EXISTS(SELECT 1 FROM versions WHERE invocation=?1)
          AND NOT EXISTS(SELECT 1 FROM outbox WHERE invocation=?1)",
        params![invocation,work,actor,digest], |row| row.get(0),
    )?;
    if !untouched || receipt.audit.invocation_id != invocation {
        return Err(failure("inference recovery requires a failed attempt with no adopted state or effects"));
    }
    let previous: Option<String> = db.query_row(
        "SELECT id FROM invocations WHERE actor=?1 AND id NOT LIKE 'appr-%' AND id NOT LIKE 'probe-%' AND state NOT GLOB 'probe_*' AND rowid<(SELECT rowid FROM invocations WHERE id=?2) ORDER BY rowid DESC LIMIT 1",
        params![actor, invocation], |row| row.get(0),
    ).optional()?;
    let previous = previous.map(|id| scheduled(db, &id)).transpose()?.flatten();
    let failures = previous.as_ref().map(|value| {
        value["consecutive_failures"].as_u64()
            .ok_or_else(|| failure("invalid retained inference recovery count"))
    }).transpose()?.unwrap_or(0).checked_add(1)
        .ok_or_else(|| failure("inference recovery count overflow"))?;
    // Space attempts during sustained outages without hammering storage or
    // providers; the interval saturates at 300s, not the number of attempts.
    // Scheduling remains subject to all controls and explicit stops.
    const BACKOFF_SECONDS: &[i64] = &[5, 10, 20, 40, 60, 120, 300];
    let idx = usize::try_from(failures - 1)
        .unwrap_or(BACKOFF_SECONDS.len() - 1)
        .min(BACKOFF_SECONDS.len() - 1);
    let delay_seconds = BACKOFF_SECONDS[idx];
    let not_before_unix = now().checked_add(delay_seconds)
        .ok_or_else(|| failure("inference recovery time overflow"))?;
    store::event(db, work, "runtime", actor, "inference_recovery_scheduled", &json!({
        "failed_invocation":invocation,
        "failed_receipt":receipt_reference,
        "cause":cause,"http_status":receipt.http_status,
        "consecutive_failures":failures,
        "delay_seconds":delay_seconds,
        "not_before_unix":not_before_unix,
        "fresh_inference":true,
        "prior_response_adopted":false,
        "external_operations_replayed":false,
        "remote_stop_confirmed":receipt.remote_stop_confirmed,
        "remote_effects_and_charges_may_remain":receipt.remote_effects_and_charges_may_remain,
        "meaning":"A transport or temporary service failure left no complete decision and adopted no state or operations. Fresh inference may be scheduled after this time using current state and selected context. All controls, explicit stops and current authority still apply. This does not establish remote termination or zero charges."
    }), Some(invocation))?;
    Ok(true)
}
