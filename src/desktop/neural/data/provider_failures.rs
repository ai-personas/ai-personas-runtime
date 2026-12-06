use super::*;

// Unknown stream labels are retained as digests rather than free-form provider
// text. Recognize only the exact documented label, never an error-message substring.
fn stream_label(diagnostic: &Value, field: &str, label: &str) -> bool {
    diagnostic[field] == label
        || (diagnostic[field] == "unrecognized"
            && diagnostic[format!("{field}_sha256")]
                == ai_personas::store::sha256_bytes(label.as_bytes()))
}

fn failed_attempt(db: &Connection, call: &str, digest: &str) -> neural::Result<Value> {
    let receipt: Value = store::object(db, digest)?;
    if receipt["audit"]["invocation_id"] != call || receipt["response_completed"] != false {
        return Ok(Value::Null);
    }
    let http = &receipt["http_diagnostic"];
    let stream = &receipt["stream_diagnostic"];
    let http_status = receipt["http_status"].as_u64();
    let http_msg = http["message"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let lower_msg = http_msg.map(str::to_ascii_lowercase).unwrap_or_default();
    let daily_free_quota = http_status == Some(429)
        && (lower_msg.contains("free-models-per-day")
            || lower_msg.contains("daily limit")
            || lower_msg.contains("per-day"));
    let credits_quota = http_status == Some(402)
        || (http_status.is_some_and(|s| s >= 400)
            && (lower_msg.contains("insufficient credits")
                || lower_msg.contains("more credits")
                || lower_msg.contains("insufficient_quota")
                || lower_msg.contains("quota exceeded")));
    let rate_limited = http_status == Some(429) && !daily_free_quota;
    let quota = daily_free_quota
        || credits_quota
        || (http_status.is_some_and(|s| s >= 400)
            && http["body_complete"] == true && http["json_observed"] == true
            && (http["error_type"] == "insufficient_quota" || http["error_code"] == "insufficient_quota"))
        || (stream["stage"] == "event"
            && matches!(stream["event_type"].as_str(), Some("error" | "response.error" | "response.failed"))
            && (stream_label(stream, "remote_error_type", "insufficient_quota")
                || stream_label(stream, "remote_error_code", "insufficient_quota")));
    let connection = receipt["audit"]["transport_profile"].as_str()
        .and_then(crate::desktop::providers::transport_label).unwrap_or("Model provider");
    let overloaded_stream = receipt["http_status"] == 200
        && receipt["reported_terminal_status"].is_null()
        && stream["stage"] == "event"
        && matches!(stream["event_type"].as_str(), Some("error" | "response.error"))
        && (stream_label(stream, "remote_error_type", "overloaded_error")
            || stream_label(stream, "remote_error_type", "api_error")
            || stream_label(stream, "remote_error_type", "service_unavailable_error")
            || stream_label(stream, "remote_error_type", "server_error")
            || stream_label(stream, "remote_error_code", "server_is_overloaded")
            || stream_label(stream, "remote_error_code", "server_error"));
    let quota_kind = if daily_free_quota {
        Some("daily_free_limit")
    } else if quota {
        Some("insufficient_quota")
    } else if rate_limited {
        Some("rate_limit")
    } else if overloaded_stream {
        Some("overloaded")
    } else {
        None
    };
    let summary = if daily_free_quota {
        Some(format!(
            "{connection}: daily free-model quota reached (HTTP 429)"
        ))
    } else if quota {
        Some(match http_msg {
            Some(msg) => {
                let short: String = msg.chars().take(120).collect();
                format!("{connection}: quota exhausted — {short}")
            }
            None => format!("{connection}: insufficient quota"),
        })
    } else if rate_limited {
        Some(match http_msg {
            Some(msg) => {
                let short: String = msg.chars().take(120).collect();
                format!("{connection}: rate limited (HTTP 429) — {short}")
            }
            None => format!("{connection}: rate limited (HTTP 429)"),
        })
    } else if overloaded_stream {
        Some(format!("{connection}: provider reported an overloaded server"))
    } else if receipt["http_status"] == 200 && receipt["reported_terminal_status"].is_null()
        && stream["stage"] == "event" && stream["event_type"] == "response.output_item.added"
        && stream["rule"] == "message_added_shape"
    {
        // The diagnostic identifies the failed check, not the raw item or its status.
        let problem = match stream["field"].as_str() {
            Some("status") => Some("a new assistant message had an unsupported status for this recorded call"),
            Some("role") => Some("a new message had an unexpected author role"),
            Some("content") => Some("a new assistant message already contained text"),
            _ => None,
        };
        problem.map(|problem| {
            match (stream["event_index"].as_u64(), receipt["event_count"].as_u64()) {
                (Some(i), Some(n)) if i > 0 && i <= n => format!("{connection}: {problem} (stream event {i})"),
                _ => format!("{connection}: {problem}"),
            }
        })
    } else {
        None
    };
    Ok(json!({
        "receipt": format!("object:{digest}"),
        "connection": connection,
        "http_status": http_status,
        "quota": quota,
        "rate_limited": rate_limited,
        "quota_kind": quota_kind,
        "message": http_msg,
        "rate_limit": receipt.get("rate_limit").cloned().unwrap_or(Value::Null),
        "summary": summary,
    }))
}

pub(super) fn for_event(
    db: &Connection, actor: &str, work: &str, target: &str, invocation: Option<&str>, body: &Value,
) -> neural::Result<Value> {
    let Some(call) = invocation else { return Ok(Value::Null) };
    let Some(digest) = body["receipt"].as_str().and_then(|v| v.strip_prefix("object:")) else {
        return Ok(Value::Null);
    };
    if actor != "runtime" || body["invocation"] != call {
        return Ok(Value::Null);
    }
    let matches: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM invocations WHERE id=?1 AND work=?2 AND actor=?3
         AND state='provider_failed' AND receipt=?4)", (call, work, target, digest), |r| r.get(0),
    )?;
    if matches { failed_attempt(db, call, digest) } else { Ok(Value::Null) }
}

/// Show the last call beside a current runtime pause. A previous failure must
/// not replace a newer success, an unrelated operator pause, or the control reason.
pub(super) fn for_holds(db: &Connection, status: &mut Value) -> neural::Result<()> {
    let mut latest = db.prepare(
        "SELECT id,state,receipt FROM invocations WHERE actor=?1 ORDER BY rowid DESC LIMIT 1",
    )?;
    for control in status["controls"].as_array_mut().into_iter().flatten() {
        if control["state"] != "paused" || control["origin"]["kind"] != "runtime" {
            continue;
        }
        let Some(actor) = control["scope"].as_str().and_then(|v| v.strip_prefix("persona:")) else { continue };
        let row: Option<(String, String, Option<String>)> =
            latest.query_row([actor], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).optional()?;
        if let Some((call, state, Some(digest))) = row {
            if state == "provider_failed" {
                control["last_failed_call"] = failed_attempt(db, &call, &digest)?;
            }
        }
    }
    Ok(())
}
