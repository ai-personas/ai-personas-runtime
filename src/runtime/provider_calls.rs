//! Transport futures carry actual receipts, never a mutable Runtime connection.
use super::*;
use futures_util::future::BoxFuture;

pub(in crate::runtime) struct Pending {
    pub request: PrepareRequest,
    pub completion: BoxFuture<'static, Completion>,
}

pub(in crate::runtime) struct Completion {
    pub prepared: Prepared,
    pub audit: provider::RequestAudit,
    pub intent: provider::ProviderIntent,
    pub cancellation: provider::Cancellation,
    pub runtime_control_observation: Option<Value>,
    pub outcome: std::result::Result<provider::ProviderOutput, provider::ProviderError>,
}

fn stop_event(event: &Value, request: &PrepareRequest) -> bool {
    (event["work"] == request.work
        && matches!(event["kind"].as_str(), Some("pause" | "closeout")))
        || (event["persona"] == request.persona
            && event["kind"] == "persona_lifecycle_control"
            && matches!(event["notice"]["action"].as_str(), Some("pause" | "quarantine")))
}

fn stop_receipt(request: &PrepareRequest, revision: u64, phase: &w::Phase, explicit: bool) -> Value {
    json!({"kind":"runtime_stop_observed", "work":request.work,
        "persona":request.persona, "runtime_revision":revision,
        "explicit_stop_observed":explicit, "phase":phase,
        "local_cancellation_requested":true, "remote_stop_confirmed":false})
}

fn process_stop(request: &PrepareRequest) -> Option<Value> {
    crate::process_control::signal().map(|signal| json!({
        "kind":"foreground_process_interrupted", "signal":signal,
        "work":request.work, "persona":request.persona,
        "local_cancellation_requested":true, "remote_stop_confirmed":false
    }))
}

/// Observe the same controls before dispatch, including a stop followed by
/// resumption while this request was being prepared. It grants no new route.
pub(super) fn state_stop(
    state: &State, revision: u64, event_cursor: usize, request: &PrepareRequest,
) -> Result<Option<Value>> {
    if let Some(observation) = process_stop(request) {
        return Ok(Some(observation));
    }
    require(event_cursor <= state.operator_events.len(), "transport control history was shortened")?;
    let phase = &state.board.work(&w::WorkId(request.work.clone()))?.phase;
    let explicit = lifecycle::reason(state, &request.persona).is_some()
        || state.operator_events[event_cursor..].iter().any(|event| stop_event(event, request));
    Ok((explicit || !matches!(phase, w::Phase::Open))
        .then(|| stop_receipt(request, revision, phase, explicit)))
}

pub(super) fn observe_stop(
    monitor: &mut s::RuntimeControlMonitor,
    event_cursor: &mut usize,
    request: &PrepareRequest,
) -> Result<Option<Value>> {
    if let Some(observation) = process_stop(request) {
        return Ok(Some(observation));
    }
    let Some(object) = monitor.changed()? else {
        return Ok(None);
    };
    require(
        object.kind == "runtime-state" && object.body["format"] == 1,
        "transport control state unavailable",
    )?;
    let phase: w::Phase =
        serde_json::from_value(object.body["board"]["works"][&request.work]["phase"].clone())?;
    let events = object.body["operator_events"]
        .as_array()
        .ok_or_else(|| held("transport control history unavailable"))?;
    require(
        *event_cursor <= events.len(),
        "transport control history was shortened",
    )?;
    let explicit_stop = events[*event_cursor..].iter().any(|event| stop_event(event, request));
    *event_cursor = events.len();
    if explicit_stop || !matches!(phase, w::Phase::Open) {
        Ok(Some(stop_receipt(request, object.revision, &phase, explicit_stop)))
    } else {
        Ok(None)
    }
}

struct CancelOnDrop(Option<provider::Cancellation>);
impl CancelOnDrop {
    fn disarm(mut self) {
        self.0.take();
    }
}
impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        if let Some(cancellation) = &self.0 {
            cancellation.cancel();
        }
    }
}

fn monitor_unavailable_receipt() -> Value {
    json!({"kind":"runtime_control_monitor_unavailable",
        "local_cancellation_requested":true,"remote_stop_confirmed":false})
}

fn spawn_control_probe(
    mut monitor: s::RuntimeControlMonitor,
    mut event_cursor: usize,
    request: PrepareRequest,
) -> tokio::task::JoinHandle<(s::RuntimeControlMonitor, usize, Option<Value>)> {
    tokio::task::spawn_blocking(move || {
        let observation = observe_stop(&mut monitor, &mut event_cursor, &request)
            .unwrap_or_else(|_| Some(monitor_unavailable_receipt()));
        (monitor, event_cursor, observation)
    })
}

fn is_non_retryable_http_diag(diag: &provider::HttpErrorDiagnostic) -> bool {
    matches!(
        diag.error_type,
        Some(
            "authentication_error"
                | "permission_error"
                | "insufficient_quota"
                | "billing_error"
                | "invalid_request_error"
                | "rate_limit_error"
                | "not_found_error"
                | "request_too_large"
                | "exceed_context_size_error"
        )
    ) || matches!(
        diag.error_code,
        Some(
            "insufficient_quota"
                | "invalid_api_key"
                | "model_not_found"
                | "context_length_exceeded"
                | "exceed_context_size_error"
                | "rate_limit_exceeded"
        )
    )
}

fn is_transient_colab_transport_failure(error: &provider::ProviderError) -> bool {
    let provider::ProviderError::Attempt { failure, receipt } = error else {
        return false;
    };
    match failure {
        provider::Failure::Network | provider::Failure::Timeout => true,
        provider::Failure::HttpStatus => {
            let status_transient = matches!(
                receipt.http_status,
                Some(408 | 500 | 502 | 503 | 504 | 520..=530)
            );
            let diag_ok = receipt
                .http_diagnostic
                .as_ref()
                .is_none_or(|d| !d.body_complete || !is_non_retryable_http_diag(d));
            status_transient && diag_ok
        }
        provider::Failure::Protocol => {
            receipt.stream_bytes_observed == 0
                || receipt
                    .stream_diagnostic
                    .as_ref()
                    .is_some_and(|d| d.rule == "eof_unfinished_or_uncompleted")
        }
        provider::Failure::RemoteFailure => {
            receipt.stream_diagnostic.as_ref().is_some_and(|d| {
                matches!(
                    d.remote_error_type,
                    Some("service_unavailable_error" | "server_error" | "overloaded_error")
                ) && d.remote_error_code != Some("insufficient_quota")
            })
        }
        _ => false,
    }
}

async fn probe_and_recover_colab_bridge(cancellation: &provider::Cancellation) {
    let endpoint_base = tokio::task::spawn_blocking(|| {
        crate::colab_cli::load_colab_state()
            .map(|s| s.endpoint_base)
            .unwrap_or_else(|| {
                crate::colab_cli::default_endpoint_base(crate::colab_cli::DEFAULT_COLAB_CLI_PORT)
            })
    })
    .await
    .unwrap_or_else(|_| {
        crate::colab_cli::default_endpoint_base(crate::colab_cli::DEFAULT_COLAB_CLI_PORT)
    });

    // Brief backoff before re-probing so a transient kernel slot recycle or
    // SSH keepalive hiccup can settle without unnecessary teardown.
    tokio::select! {
        biased;
        _ = cancellation.cancelled() => return,
        _ = tokio::time::sleep(std::time::Duration::from_secs(1)) => {}
    }

    let cancel_flag = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let recovery = crate::colab_cli::runtime::recover_colab_bridge_if_degraded(
        &endpoint_base,
        cancel_flag.clone(),
    );
    tokio::pin!(recovery);
    tokio::select! {
        biased;
        _ = cancellation.cancelled() => {
            cancel_flag.store(true, std::sync::atomic::Ordering::Release);
        }
        _ = tokio::time::timeout(std::time::Duration::from_secs(90), &mut recovery) => {}
    }
}

pub(super) fn pending(
    prepared: Prepared,
    audit: provider::RequestAudit,
    intent: provider::ProviderIntent,
    cancellation: provider::Cancellation,
    monitor: s::RuntimeControlMonitor,
    event_cursor: usize,
    mut transport: BoxFuture<
        'static,
        std::result::Result<provider::ProviderOutput, provider::ProviderError>,
    >,
) -> Pending {
    let request = prepared.request.clone();
    // Construct outside the async body so dropping an unpolled future also
    // cancels its local transport. No cancellation proves remote termination.
    let guard = CancelOnDrop(Some(cancellation.clone()));
    Pending {
        request,
        completion: Box::pin(async move {
            let mut runtime_control_observation = None;
            let mut monitor_state = Some((monitor, event_cursor));
            let mut probe: Option<
                tokio::task::JoinHandle<(s::RuntimeControlMonitor, usize, Option<Value>)>,
            > = None;
            let mut interval = tokio::time::interval(std::time::Duration::from_millis(250));
            interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            let outcome = loop {
                let has_probe = probe.is_some();
                let should_tick = runtime_control_observation.is_none() && !has_probe;
                tokio::select! {
                    outcome = &mut transport => {
                        if runtime_control_observation.is_none() {
                            if let Some(observation) = process_stop(&prepared.request) {
                                cancellation.cancel();
                                runtime_control_observation = Some(observation);
                            } else {
                                let current_state = if let Some(handle) = probe.take() {
                                    match handle.await {
                                        Ok((_, _, Some(obs))) => {
                                            cancellation.cancel();
                                            runtime_control_observation = Some(obs);
                                            None
                                        }
                                        Ok((mon, cursor, None)) => Some((mon, cursor)),
                                        Err(_) => {
                                            cancellation.cancel();
                                            runtime_control_observation =
                                                Some(monitor_unavailable_receipt());
                                            None
                                        }
                                    }
                                } else {
                                    monitor_state.take()
                                };
                                if let Some((mon, cursor)) = current_state {
                                    match spawn_control_probe(
                                        mon,
                                        cursor,
                                        prepared.request.clone(),
                                    )
                                    .await
                                    {
                                        Ok((_, _, obs)) => {
                                            if obs.is_some() {
                                                cancellation.cancel();
                                            }
                                            runtime_control_observation = obs;
                                        }
                                        Err(_) => {
                                            cancellation.cancel();
                                            runtime_control_observation =
                                                Some(monitor_unavailable_receipt());
                                        }
                                    }
                                }
                            }
                        }
                        break outcome;
                    }
                    res = async {
                        match probe.as_mut() {
                            Some(handle) => handle.await,
                            None => std::future::pending().await,
                        }
                    }, if has_probe => {
                        probe = None;
                        match res {
                            Ok((mon, cursor, obs)) => {
                                monitor_state = Some((mon, cursor));
                                if obs.is_some() {
                                    cancellation.cancel();
                                    runtime_control_observation = obs;
                                }
                            }
                            Err(_) => {
                                cancellation.cancel();
                                runtime_control_observation =
                                    Some(monitor_unavailable_receipt());
                            }
                        }
                    }
                    _ = interval.tick(), if should_tick => {
                        if let Some(observation) = process_stop(&prepared.request) {
                            cancellation.cancel();
                            runtime_control_observation = Some(observation);
                        } else if let Some((mon, cursor)) = monitor_state.take() {
                            probe = Some(spawn_control_probe(
                                mon,
                                cursor,
                                prepared.request.clone(),
                            ));
                        }
                    }
                }
            };
            if audit.transport_profile == provider::AccessMode::ColabCli.profile()
                && runtime_control_observation.is_none()
                && !cancellation.is_cancelled()
                && outcome
                    .as_ref()
                    .err()
                    .is_some_and(is_transient_colab_transport_failure)
            {
                probe_and_recover_colab_bridge(&cancellation).await;
            }
            guard.disarm();
            Completion {
                prepared,
                audit,
                intent,
                cancellation,
                runtime_control_observation,
                outcome,
            }
        }),
    }
}
