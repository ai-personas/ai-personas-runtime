//! Shared provider error classification: allowlisted error types and codes,
//! canonical HTTP status mapping, and context-length overflow detection.
use super::digest;
use serde_json::Value;

pub(super) const ERROR_TYPES: &[&str] = &[
    "invalid_request_error",
    "authentication_error",
    "permission_error",
    "not_found_error",
    "request_too_large",
    "billing_error",
    "rate_limit_error",
    "insufficient_quota",
    "server_error",
    "service_unavailable_error",
    "overloaded_error",
    "api_error",
    "exceed_context_size_error",
];

pub(super) const ERROR_CODES: &[&str] = &[
    "unsupported_parameter",
    "unknown_parameter",
    "invalid_value",
    "invalid_api_key",
    "model_not_found",
    "context_length_exceeded",
    "exceed_context_size_error",
    "rate_limit_exceeded",
    "insufficient_quota",
    "server_error",
    "server_is_overloaded",
    "slow_down",
    "invalid_encrypted_content",
];

/// Sanitized, bounded remote error labels suitable for `StreamDiagnostic`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct RemoteErrorLabels {
    pub(super) error_type: Option<&'static str>,
    pub(super) error_code: Option<&'static str>,
    pub(super) error_type_sha256: Option<String>,
    pub(super) error_code_sha256: Option<String>,
}

/// Map a raw string label against an allowlist, returning `"unrecognized"` when
/// present but absent from `labels`.
pub(super) fn known_label(value: Option<&str>, labels: &[&'static str]) -> Option<&'static str> {
    value.map(|value| {
        labels
            .iter()
            .copied()
            .find(|label| *label == value)
            .unwrap_or("unrecognized")
    })
}

/// Map a raw provider error type string to a canonical static label.
pub(super) fn classify_error_type_str(raw: Option<&str>) -> Option<&'static str> {
    match raw {
        Some(
            "unavailable_error"
            | "timeout_error"
            | "gateway_timeout"
            | "bad_gateway"
            | "connection_error"
            | "proxy_error",
        ) => Some("service_unavailable_error"),
        other => known_label(other, ERROR_TYPES),
    }
}

/// Map a raw provider error code string to a canonical static label.
pub(super) fn classify_error_code_str(raw: Option<&str>) -> Option<&'static str> {
    known_label(raw, ERROR_CODES)
}

/// Sanitize an arbitrary JSON field against an allowlist, returning both the
/// bounded static label and a SHA-256 fingerprint when the string is unrecognized.
pub(super) fn sanitize_label(
    value: Option<&Value>,
    allowlist: &[&'static str],
) -> (Option<&'static str>, Option<String>) {
    match value {
        None | Some(Value::Null) => (None, None),
        Some(Value::String(s)) => match allowlist.iter().copied().find(|label| *label == s.as_str()) {
            Some(label) => (Some(label), None),
            None => (Some("unrecognized"), Some(digest(s.as_bytes()))),
        },
        Some(_) => (Some("non_string"), None),
    }
}

/// Sanitize a JSON error `type` value, including alias normalization.
pub(super) fn sanitize_error_type(
    value: Option<&Value>,
) -> (Option<&'static str>, Option<String>) {
    match value {
        Some(Value::String(s))
            if matches!(
                s.as_str(),
                "unavailable_error"
                    | "timeout_error"
                    | "gateway_timeout"
                    | "bad_gateway"
                    | "connection_error"
                    | "proxy_error"
            ) =>
        {
            (Some("service_unavailable_error"), None)
        }
        other => sanitize_label(other, ERROR_TYPES),
    }
}

/// Map an integer HTTP status code embedded in a gateway error payload
/// (e.g. OpenRouter or local OpenAI-compatible servers) to its canonical
/// `(error_type, default_error_code)` pair.
pub(super) fn classify_http_status(code: u64) -> Option<(&'static str, Option<&'static str>)> {
    match code {
        400 | 422 => Some(("invalid_request_error", None)),
        401 => Some(("authentication_error", None)),
        402 => Some(("billing_error", Some("insufficient_quota"))),
        403 => Some(("permission_error", None)),
        404 => Some(("not_found_error", None)),
        408 | 502 | 503 | 504 | 520..=530 => Some(("service_unavailable_error", None)),
        413 => Some(("request_too_large", None)),
        429 => Some(("rate_limit_error", Some("rate_limit_exceeded"))),
        500..=599 => Some(("server_error", None)),
        _ => None,
    }
}

/// Recognize provider error messages indicating prompt/context-window overflow
/// across OpenAI, Anthropic, OpenRouter, and local LLM servers.
pub(super) fn is_context_length_overflow_message(message: &str) -> bool {
    let lower = message.to_ascii_lowercase();
    lower.contains("prompt is too long")
        || lower.contains("maximum context length")
        || lower.contains("context_length_exceeded")
        || lower.contains("context length exceeded")
        || lower.contains("exceeds the available context size")
        || lower.contains("exceed_context_size_error")
        || lower.contains("exceeds the model's maximum context")
        || (lower.contains("context window") && lower.contains("exceed"))
        || (lower.contains("token limit") && lower.contains("exceed"))
        || lower.contains("input is too long")
}

/// Whether the classified error labels or message indicate a context-length overflow.
pub(super) fn is_context_length_overflow(
    error_type: Option<&str>,
    error_code: Option<&str>,
    message: Option<&str>,
) -> bool {
    error_type == Some("exceed_context_size_error")
        || error_code == Some("exceed_context_size_error")
        || error_code == Some("context_length_exceeded")
        || message.is_some_and(is_context_length_overflow_message)
}

/// Classify a streaming provider error payload (`type`, `code`, `message`) into
/// sanitized, bounded `RemoteErrorLabels`.
pub(super) fn classify_remote_error(
    error_type: Option<&Value>,
    error_code: Option<&Value>,
    message: Option<&str>,
) -> RemoteErrorLabels {
    let (mut remote_type, mut remote_type_sha256) = sanitize_error_type(error_type);
    let (mut remote_code, mut remote_code_sha256) =
        if let Some(num) = error_code.and_then(Value::as_u64) {
            if let Some((mapped_type, mapped_code)) = classify_http_status(num) {
                if remote_type.is_none() {
                    remote_type = Some(mapped_type);
                    remote_type_sha256 = None;
                }
                (mapped_code, None)
            } else {
                (Some("unrecognized"), Some(digest(num.to_string().as_bytes())))
            }
        } else {
            sanitize_label(error_code, ERROR_CODES)
        };

    if is_context_length_overflow(remote_type, remote_code, message) {
        if remote_type.is_none() {
            remote_type = Some("invalid_request_error");
            remote_type_sha256 = None;
        }
        remote_code = Some("context_length_exceeded");
        remote_code_sha256 = None;
    }

    RemoteErrorLabels {
        error_type: remote_type,
        error_code: remote_code,
        error_type_sha256: remote_type_sha256,
        error_code_sha256: remote_code_sha256,
    }
}
