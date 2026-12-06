//! HTTP failure metadata and credential-redacted structured explanations.
use super::*;

#[derive(Clone, Debug, Serialize)]
pub struct Diagnostic {
    pub body_bytes_observed: usize,
    pub body_sha256: String,
    pub body_complete: bool,
    pub json_observed: bool,
    pub error_type: Option<&'static str>,
    pub error_code: Option<&'static str>,
    pub unsupported_parameter: Option<&'static str>,
    /// Structured provider explanation, with request credentials removed.
    pub message: Option<String>,
    pub message_redacted: bool,
}

const MAX_CAPTURE_BYTES: usize = 256 * 1024;
const MAX_ERROR_BODY_BYTES: usize = 2 * 1024 * 1024;

pub(super) struct Capture {
    bytes: Vec<u8>,
    observed: usize,
    truncated: bool,
    hash: Sha256,
    secrets: [Secret; 2],
    private_input: bool,
}

impl Capture {
    pub fn new(secrets: [Secret; 2], private_input: bool) -> Self {
        Self {
            bytes: Vec::new(),
            observed: 0,
            truncated: false,
            hash: Sha256::new(),
            secrets,
            private_input,
        }
    }

    /// Buffers up to `MAX_CAPTURE_BYTES` for structured JSON diagnostics while
    /// hashing up to `MAX_ERROR_BODY_BYTES`. Returns `false` once the stream
    /// exceeds `MAX_ERROR_BODY_BYTES` so callers stop reading unbounded errors.
    pub fn push(&mut self, bytes: &[u8]) -> bool {
        let remaining_stream = MAX_ERROR_BODY_BYTES.saturating_sub(self.observed);
        let accepted = bytes.len().min(remaining_stream);
        if accepted > 0 {
            let chunk = &bytes[..accepted];
            self.hash.update(chunk);
            self.observed += accepted;
            let remaining_buf = MAX_CAPTURE_BYTES.saturating_sub(self.bytes.len());
            if remaining_buf > 0 {
                let copy = chunk.len().min(remaining_buf);
                self.bytes.extend_from_slice(&chunk[..copy]);
            }
            if self.bytes.len() < self.observed {
                self.truncated = true;
            }
        }
        if bytes.len() > accepted {
            self.truncated = true;
            return false;
        }
        true
    }

    pub fn diagnostic(&self, complete: bool) -> Diagnostic {
        let complete = complete && !self.truncated;
        let mut result = Diagnostic {
            body_bytes_observed: self.observed,
            body_sha256: hex::encode(self.hash.clone().finalize()),
            body_complete: complete,
            json_observed: false,
            error_type: None,
            error_code: None,
            unsupported_parameter: None,
            message: None,
            message_redacted: false,
        };
        if !complete { return result; }
        let Ok(value) = serde_json::from_slice::<Value>(&self.bytes) else { return result; };
        result.json_observed = true;
        // Responses standalone error events can use flat code/message fields;
        // HTTP and some streaming routes use the nested error object.
        let error = value.get("error").filter(|error| error.is_object()).unwrap_or(&value);
        if let Some(message) = error["message"].as_str().or_else(|| value["detail"].as_str()) {
            let mut message = message.to_owned();
            // A provider can echo a fragment of an opaque input item. Keep the
            // response digest and structural error fields; never expose such
            // partial item bodies through ordinary recovery diagnostics.
            if self.private_input {
                message = "[Provider explanation withheld for a request containing private continuation items]".into();
                result.message_redacted = true;
            }
            for secret in &self.secrets {
                if message.contains(secret.expose()) {
                    message = message.replace(secret.expose(), "[REDACTED]");
                    result.message_redacted = true;
                }
            }
            result.message = Some(message);
        }
        result.error_type = known(error["type"].as_str(), &[
            "invalid_request_error", "authentication_error", "permission_error",
            "not_found_error", "request_too_large", "billing_error",
            "rate_limit_error", "insufficient_quota", "server_error",
            "service_unavailable_error", "overloaded_error", "api_error",
            "exceed_context_size_error",
        ]);
        result.error_code = known(error["code"].as_str(), &[
            "unsupported_parameter", "unknown_parameter", "invalid_value", "invalid_api_key",
            "model_not_found", "context_length_exceeded", "exceed_context_size_error",
            "rate_limit_exceeded", "insufficient_quota", "server_error",
            "invalid_encrypted_content",
        ]);
        if result.error_type == Some("exceed_context_size_error") && result.error_code.is_none() {
            result.error_code = Some("context_length_exceeded");
        }
        const PARAMETERS: &[&str] = &[
            "model", "store", "stream", "instructions", "input", "reasoning", "text",
            "prompt_cache_options", "prompt_cache_breakpoint", "prompt_cache_key",
            "prompt_cache_retention", "cache_control", "cache_prompt",
            "max_output_tokens", "temperature", "top_p",
        ];
        if matches!(result.error_code, Some("unsupported_parameter" | "unknown_parameter")) {
            result.unsupported_parameter = known(error["param"].as_str(), PARAMETERS);
        }
        // The traditional ChatGPT route may use a JSON detail string instead
        // of the public API's error object. Recognize only complete fixed forms.
        for message in [value["detail"].as_str(), error["message"].as_str()].into_iter().flatten() {
            for parameter in PARAMETERS {
                for prefix in ["Unsupported parameter: ", "Unknown parameter: ", "Unrecognized request argument supplied: "] {
                    if [format!("{prefix}{parameter}"), format!("{prefix}'{parameter}'"),
                        format!("{prefix}{parameter}."), format!("{prefix}'{parameter}'.")]
                        .iter().any(|form| form == message)
                    {
                        result.unsupported_parameter = Some(parameter);
                    }
                }
                if message == format!("{parameter} is not supported on this model") {
                    result.unsupported_parameter = Some(parameter);
                }
            }
        }
        result
    }
}

fn known(value: Option<&str>, labels: &[&'static str]) -> Option<&'static str> {
    value.map(|value| labels.iter().copied().find(|label| *label == value).unwrap_or("unrecognized"))
}

/// Some routes report an input-field length rejection without the usual
/// context_length_exceeded code. Recognize the complete structured explanation,
/// not a guessed request ceiling or a substring in arbitrary provider output.
/// The caller must still bind the HTTP failure to its exact admitted request.
pub(crate) fn input_text_length_rejected(diagnostic: &Value) -> bool {
    if diagnostic["body_complete"] != true || diagnostic["json_observed"] != true {
        return false;
    }
    if diagnostic["error_type"] == "exceed_context_size_error"
        || diagnostic["error_code"] == "exceed_context_size_error"
    {
        return true;
    }
    if diagnostic["error_type"] != "invalid_request_error"
        || diagnostic["message_redacted"] != false
    {
        return false;
    }
    let number = |text: &str| -> Option<u64> {
        (!text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit()))
            .then(|| text.parse().ok()).flatten()
    };
    let reported_lengths = || -> Option<(u64, u64)> {
        let message = diagnostic["message"].as_str()?;
        let rest = message.strip_prefix("Invalid 'input[")?;
        let (input_index, rest) = rest.split_once("].content[")?;
        let (content_index, rest) = rest.split_once(
            "].text': string too long. Expected a string with maximum length ")?;
        number(input_index)?;
        number(content_index)?;
        let (maximum, actual) = rest.split_once(", but got a string with length ")?;
        Some((number(maximum)?, number(actual.strip_suffix(" instead.")?)?))
    };
    reported_lengths().is_some_and(|(maximum, actual)| actual > maximum)
}
/// Recognize the observed, complete image-capacity refusal. The provider's
/// reported numbers remain evidence; they do not become application limits.
pub(crate) fn input_image_patch_rejection(diagnostic: &Value) -> Option<(u64, u64)> {
    if diagnostic["body_complete"] != true || diagnostic["json_observed"] != true
        || diagnostic["error_type"] != "invalid_request_error"
        || diagnostic["error_code"] != "invalid_value"
        || diagnostic["message_redacted"] != false
    {
        return None;
    }
    let number = |text: &str| -> Option<u64> {
        (!text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit()))
            .then(|| text.parse().ok()).flatten()
    };
    let rest = diagnostic["message"].as_str()?
        .strip_prefix("The image you provided requires ")?;
    let (required, maximum) = rest.split_once(
        " patches after processing, exceeding the limit of ")?;
    let required = number(required)?;
    let maximum = number(maximum.strip_suffix(". Please resize the image and try again.")?)?;
    (required > maximum).then_some((required, maximum))
}
