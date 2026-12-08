//! Local OpenAI-compatible Chat Completions wire handling (`llama-server`,
//! Ollama, vLLM, LM Studio, etc. on loopback). Provider events remain native
//! evidence; they are never rewritten as fictitious Responses events.
use super::*;

fn wire_image_detail(detail: ImageDetail) -> &'static str {
    match detail {
        ImageDetail::Auto => "auto",
        ImageDetail::Low => "low",
        ImageDetail::High | ImageDetail::Original => "high",
    }
}

fn user_message(text: &str, images: &[ImageInput]) -> Value {
    if images.is_empty() {
        json!({"role": "user", "content": text})
    } else {
        let mut content = vec![json!({"type": "text", "text": text})];
        for image in images {
            content.push(json!({
                "type": "image_url",
                "image_url": {"url": image.image_url, "detail": wire_image_detail(image.detail)}
            }));
        }
        json!({"role": "user", "content": content})
    }
}

/// Whether the local model's Jinja chat template supports consecutive `role: "user"`
/// messages without throwing a strict-alternation error. Templates like Mistral/Mixtral/
/// Ministral/Devstral/Codestral/Pixtral/Mathstral, Gemma, Granite, and Command-R enforce
/// strict user/assistant alternation, whereas Qwen/ChatML/Llama-3/Phi/GPT-OSS accept
/// consecutive user messages so `llama.cpp` hybrid/recurrent KV checkpoints can preserve
/// the stable persona/workspace prefix across turns.
fn supports_consecutive_user_messages(model: &str) -> bool {
    let lower = model.to_ascii_lowercase();
    ![
        "mistral",
        "mixtral",
        "ministral",
        "devstral",
        "codestral",
        "pixtral",
        "mathstral",
        "gemma",
        "granite",
        "command-r",
    ]
    .iter()
    .any(|strict| lower.contains(strict))
}

pub(super) fn current_messages(
    profile: &WireProfile,
    model: &str,
    prompt: &str,
    reusable_prefix_bytes: Option<usize>,
    stable_user_prefix_bytes: Option<usize>,
    images: &[ImageInput],
) -> Result<Vec<Value>, Failure> {
    let mut out = Vec::with_capacity(3);
    let (prefix_offset, changing_text) = if let Some(boundary) = reusable_prefix_bytes {
        if boundary == 0 || boundary >= prompt.len() || !prompt.is_char_boundary(boundary) {
            return Err(Failure::Configuration);
        }
        let (prefix, changing) = prompt.split_at(boundary);
        let sys = format!("{}\n\n{prefix}", profile.instructions);
        out.push(json!({"role": "system", "content": sys}));
        (boundary, changing)
    } else {
        out.push(json!({"role": "system", "content": profile.instructions}));
        (0, prompt)
    };
    if images.is_empty() && supports_consecutive_user_messages(model) {
        if let Some(split) = stable_user_prefix_bytes {
            if split > prefix_offset && split < prompt.len() && prompt.is_char_boundary(split) {
                let rel = split - prefix_offset;
                let (stable_part, volatile_part) = changing_text.split_at(rel);
                if !stable_part.is_empty() && !volatile_part.is_empty() {
                    out.push(user_message(stable_part, images));
                    out.push(user_message(volatile_part, images));
                    return Ok(out);
                }
            }
        }
    }
    out.push(user_message(changing_text, images));
    Ok(out)
}

pub(super) fn append_turn(
    messages: &mut Vec<Value>,
    profile: &WireProfile,
    model: &str,
    prompt: &str,
    reusable_prefix_bytes: Option<usize>,
    stable_user_prefix_bytes: Option<usize>,
    images: &[ImageInput],
) -> Result<(), Failure> {
    let mut current = current_messages(
        profile,
        model,
        prompt,
        reusable_prefix_bytes,
        stable_user_prefix_bytes,
        images,
    )?;
    if messages.is_empty() {
        messages.extend(current);
    } else if messages[0]["role"] != "system" {
        if current.len() < 2 {
            return Err(Failure::Configuration);
        }
        let system = current.remove(0);
        messages.insert(0, system);
        messages.extend(current);
    } else if messages[0] == current[0] {
        if current.len() < 2 {
            return Err(Failure::Configuration);
        }
        messages.extend(current.into_iter().skip(1));
    } else {
        // System prompt or reusable prefix changed since turn 0: keep messages[0]
        // intact for KV cache reuse and send the full prompt in this user turn so
        // prompt[..boundary] is never dropped.
        messages.push(user_message(prompt, images));
    }
    Ok(())
}

/// Remove JSON Schema conditional keywords (`if`/`then`/`else`/`allOf`), integer
/// width formats, and verbose annotations that slow or break llama.cpp's GBNF
/// schema compiler, recursing structurally so property/definition keys are never
/// deleted. Native adoption in Rust always validates the full contract after
/// generation.
fn sanitize_schema_node(node: &mut Value) {
    if matches!(node, Value::Bool(true)) {
        *node = json!({});
        return;
    }
    let Some(object) = node.as_object_mut() else {
        return;
    };
    // Unwrap schemars-style single-element `allOf: [{"$ref": "..."}]` (which may also
    // carry annotation metadata like description/title) before stripping `allOf`.
    if !object.contains_key("$ref") {
        if let Some(ref_val) = object
            .get("allOf")
            .and_then(Value::as_array)
            .filter(|arr| arr.len() == 1)
            .and_then(|arr| arr[0].as_object())
            .filter(|obj| {
                obj.keys()
                    .all(|k| matches!(k.as_str(), "$ref" | "description" | "title" | "$comment"))
            })
            .and_then(|obj| obj.get("$ref"))
            .filter(|v| v.is_string())
            .cloned()
        {
            object.insert("$ref".into(), ref_val);
        }
    }
    for key in [
        "if",
        "then",
        "else",
        "allOf",
        "$schema",
        "$comment",
        "uniqueItems",
        "description",
    ] {
        object.remove(key);
    }
    if object
        .get("format")
        .and_then(Value::as_str)
        .is_some_and(|fmt| {
            matches!(
                fmt,
                "uint8"
                    | "uint16"
                    | "uint32"
                    | "uint64"
                    | "uint"
                    | "int8"
                    | "int16"
                    | "int32"
                    | "int64"
                    | "int"
                    | "float"
                    | "double"
            )
        })
    {
        object.remove("format");
    }
    for key in [
        "$defs",
        "definitions",
        "properties",
        "patternProperties",
        "dependentSchemas",
    ] {
        if let Some(fields) = object.get_mut(key).and_then(Value::as_object_mut) {
            for field_schema in fields.values_mut() {
                sanitize_schema_node(field_schema);
            }
        }
    }
    for key in ["oneOf", "anyOf", "prefixItems"] {
        if let Some(branches) = object.get_mut(key).and_then(Value::as_array_mut) {
            for branch in branches {
                sanitize_schema_node(branch);
            }
        }
    }
    if let Some(items) = object.get_mut("items") {
        match items {
            Value::Array(arr) => {
                for elem in arr {
                    sanitize_schema_node(elem);
                }
            }
            other => sanitize_schema_node(other),
        }
    }
    for key in [
        "additionalItems",
        "contains",
        "not",
        "propertyNames",
        "unevaluatedItems",
        "contentSchema",
    ] {
        if let Some(child) = object.get_mut(key) {
            sanitize_schema_node(child);
        }
    }
    for key in ["additionalProperties", "unevaluatedProperties"] {
        if let Some(child) = object.get_mut(key).filter(|v| v.is_object()) {
            sanitize_schema_node(child);
        }
    }
}

pub(super) fn sanitize_schema_for_gbnf(schema: &Value) -> Value {
    let mut cleaned = schema.clone();
    sanitize_schema_node(&mut cleaned);
    cleaned
}

/// Causal semantic field rank for `llama.cpp`'s JSON-Schema-to-GBNF compiler.
/// `llama.cpp` preserves the serialized JSON key order of every `"properties"` map
/// (`nlohmann::ordered_json`) when emitting GBNF object rules, whereas Rust's
/// `serde_json::Map` (`BTreeMap`) sorts keys alphabetically — which would force
/// local LLMs to emit `"input"` before `"tool"`, enum payloads before `"kind"`,
/// and `"continuation"` before `"operations"` / `"work"`. Emitting `"properties"`
/// in causal order here keeps `serde_json` canonical digests completely untouched
/// while giving local models natural autoregressive generation order.
fn schema_property_rank(key: &str) -> usize {
    match key {
        // Tagged enum discriminators always first
        "kind" => 0,
        // DecisionV4 header & stance
        "version" => 1,
        "invocation" => 2,
        "character_stance" => 3,
        // CharacterStance fields
        "leading_drives" => 4,
        "restrained_axes" => 5,
        "discretionary_effect" => 6,
        // Work judgment & Assessment probe fields
        "work" => 10,
        "status" => 11,
        "judgment" => 11,
        "work_choice" => 12,
        "proposed_action" => 12,
        "open_result" => 13,
        "communication" => 13,
        "basis" => 14,
        "remaining_uncertainty" => 14,
        "independent" => 15,
        "considered_experience" => 16,
        // Model transition BEFORE operations & maintenance so activate vs preserve
        // drives whether operations are emitted on Turn 2+ bootstrap and active turns.
        "next_model" => 19,
        // Operations BEFORE maintenance so operation IDs exist before being cited
        "operations" => 20,
        // Operation & anchor fields: tool FIRST so oneOf Operation branches discriminate
        // on the very first key without GBNF stack fan-out, then id -> input.
        "tool" => 21,
        "decision" => 21,
        "id" => 22,
        "outcome" => 22,
        // peer.respond input: accept -> commitment -> reason
        // persona.initialize input: package -> named_parameters
        "accept" => 23,
        "package" => 23,
        "base" => 23,
        "commitment" => 24,
        "persona" => 24,
        "question" => 24,
        "contract" => 25,
        "predecessor" => 26,
        "hidden_units" => 27,
        "intent" => 28,
        // NamedEdit fields: selector -> input -> channel -> expected -> value
        "bias" => 29,
        "output" => 30,
        "hidden_unit" => 31,
        "hidden_bias" => 32,
        "input" => 33,
        "channel" => 34,
        "expected" => 35,
        "named_parameters" => 36,
        "parameters" => 37,
        // Maintenance, trial, behavior plan, & model transition secondary fields
        "persona_maintenance" => 40,
        "plan" => 40,
        "asset_maintenance" => 41,
        "when" => 41,
        "model" => 42,
        "approach" => 42,
        "candidate" => 43,
        "alternative" => 43,
        "expected_model" => 44,
        "watch_for" => 44,
        "current_development" => 45,
        "edits" => 45,
        "follow_up" => 46,
        "prediction" => 46,
        "preserve" => 47,
        "alternative_explanation" => 48,
        "protect" => 49,
        // Context, excerpt, & appraisal
        "next_context" => 50,
        "appraisal" => 51,
        "reference" => 51,
        "axis" => 52,
        "start" => 52,
        "value" => 53,
        "end" => 53,
        "features" => 54,
        "alternatives" => 55,
        "evaluation" => 56,
        "tools" => 57,
        "references" => 58,
        "working_note" => 59,
        // Reply -> ReplyTo -> Examining -> Behavior -> Continuation LAST
        "reply" => 60,
        "reply_to" => 61,
        "examining" => 62,
        "behavior" => 63,
        "continuation" => 65,
        // Common secondary fields
        "action" => 70,
        "purpose" => 71,
        "reason" => 72,
        "evidence" => 73,
        "interpretation" => 74,
        "remaining" => 75,
        "reconsideration" => 76,
        "revisit" => 76,
        "condition" => 77,
        "at_unix" => 78,
        "event_kind" => 79,
        "wake_at_unix" => 80,
        "on_events" => 81,
        "on_peer_settled" => 82,
        "on_peer_publication" => 83,
        "peer" => 84,
        _ => 100,
    }
}

fn write_json_ordered(
    out: &mut Vec<u8>,
    value: &Value,
    in_schema: bool,
    order_keys: bool,
) -> Result<(), Failure> {
    match value {
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {
            serde_json::to_writer(&mut *out, value).map_err(|_| Failure::Configuration)?;
        }
        Value::Array(items) => {
            out.push(b'[');
            for (idx, item) in items.iter().enumerate() {
                if idx > 0 {
                    out.push(b',');
                }
                write_json_ordered(out, item, in_schema, false)?;
            }
            out.push(b']');
        }
        Value::Object(map) => {
            out.push(b'{');
            let mut entries: Vec<(&String, &Value)> = map.iter().collect();
            if in_schema && order_keys {
                entries.sort_by(|(a, _), (b, _)| {
                    schema_property_rank(a)
                        .cmp(&schema_property_rank(b))
                        .then_with(|| a.cmp(b))
                });
            }
            for (idx, (k, v)) in entries.into_iter().enumerate() {
                if idx > 0 {
                    out.push(b',');
                }
                serde_json::to_writer(&mut *out, k).map_err(|_| Failure::Configuration)?;
                out.push(b':');
                let child_in_schema = in_schema || k == "schema";
                let child_order_keys = child_in_schema && k == "properties";
                write_json_ordered(out, v, child_in_schema, child_order_keys)?;
            }
            out.push(b'}');
        }
    }
    Ok(())
}

/// Serialize a Chat Completions body preserving causal property order inside
/// `response_format.json_schema.schema` for `llama.cpp`'s GBNF compiler.
pub(super) fn encode_body(body: &Value) -> Result<Vec<u8>, Failure> {
    let mut out = Vec::with_capacity(4096);
    write_json_ordered(&mut out, body, false, false)?;
    Ok(out)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn body(
    profile: &WireProfile,
    model: &str,
    effort: &str,
    prompt: &str,
    reusable_prefix_bytes: Option<usize>,
    stable_user_prefix_bytes: Option<usize>,
    images: &[ImageInput],
    input_history: Option<&InputHistory>,
    schema: &Value,
    max_output_tokens: Option<u64>,
    include_llama_cpp_extensions: bool,
) -> Result<Value, Failure> {
    if max_output_tokens == Some(0) {
        return Err(Failure::Configuration);
    }
    let mut messages = input_history
        .map(|h| h.items(model, profile))
        .transpose()?
        .unwrap_or_default();
    append_turn(
        &mut messages,
        profile,
        model,
        prompt,
        reusable_prefix_bytes,
        stable_user_prefix_bytes,
        images,
    )?;

    let response_format = if schema == &json_object_schema() {
        json!({"type": "json_object"})
    } else {
        let cleaned = sanitize_schema_for_gbnf(schema);
        json!({
            "type": "json_schema",
            "json_schema": {
                "name": "persona_decision",
                "strict": false,
                "schema": cleaned,
            }
        })
    };

    // Control Jinja thinking / Harmony reasoning templates (Qwen3 / Qwen3.5 / DeepSeek-R1 /
    // GPT-OSS Harmony) via effort: default/low/minimal/none disable invisible <think> chains
    // and cap Harmony reasoning_effort to "low" for 3-8x faster structured GBNF decisions;
    // medium/high/xhigh enable deeper reasoning explicitly.
    let effort_norm = effort.trim().to_ascii_lowercase();
    let enable_thinking = matches!(
        effort_norm.as_str(),
        "medium" | "high" | "xhigh" | "max"
    );
    let reasoning_effort = match effort_norm.as_str() {
        "high" | "xhigh" | "max" => "high",
        "medium" => "medium",
        _ => "low",
    };

    let mut body = json!({
        "model": model,
        "stream": true,
        "stream_options": {"include_usage": true},
        "temperature": 0.3,
        "messages": messages,
        "response_format": response_format,
    });
    if include_llama_cpp_extensions {
        body["cache_prompt"] = json!(true);
        body["chat_template_kwargs"] = json!({"enable_thinking": enable_thinking});
        body["reasoning_effort"] = json!(reasoning_effort);
    }
    if let Some(max) = max_output_tokens {
        body["max_tokens"] = json!(max);
    }
    Ok(body)
}

pub(super) fn retained_decision_matches(items: &Value, expected: &[u8]) -> Option<bool> {
    let Some(output) = items["terminal_output"].as_array() else {
        return Some(false);
    };
    if items["format"] != output_items::CHAT_COMPLETIONS_FORMAT
        || !items["completed_item_events"]
            .as_object()
            .is_some_and(serde_json::Map::is_empty)
        || output.len() != 1
        || output[0]["role"] != "assistant"
        || output[0]["content"].as_str().map(str::as_bytes) != Some(expected)
    {
        return Some(false);
    }
    if let Some(hash) = items.get("decision_input_sha256") {
        if *hash != digest(expected) {
            return Some(false);
        }
    }
    Some(true)
}

/// Extract clean JSON object if a local model wrapped it in `<think>...</think>`
/// or markdown code fences (defense-in-depth for external OpenAI-compatible servers).
fn normalize_carrier_json(raw: &str) -> String {
    let mut s = raw.trim();
    if s.starts_with('{') && serde_json::from_str::<Value>(s).is_ok_and(|v| v.is_object()) {
        return s.to_owned();
    }
    while let Some(rest) = s.strip_prefix("<think>") {
        if let Some(end) = rest.find("</think>") {
            s = rest[end + "</think>".len()..].trim();
        } else {
            break;
        }
    }
    if !s.starts_with('{') && !s.starts_with("```") {
        if let Some(end) = s.find("</think>") {
            s = s[end + "</think>".len()..].trim();
            while let Some(rest) = s.strip_prefix("<think>") {
                if let Some(end) = rest.find("</think>") {
                    s = rest[end + "</think>".len()..].trim();
                } else {
                    break;
                }
            }
        }
    }
    fn strip_fence_inner(inner_raw: &str) -> &str {
        let is_fence_tag = |tag: &str| {
            tag.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        };
        if let Some((first_line, rest)) = inner_raw.split_once('\n') {
            let tag = first_line.trim();
            if tag.is_empty() || is_fence_tag(tag) {
                rest.trim()
            } else {
                inner_raw.trim()
            }
        } else {
            let trimmed = inner_raw.trim();
            if trimmed.starts_with('{') {
                trimmed
            } else if let Some((tag, rest)) = trimmed.split_once(char::is_whitespace) {
                if !tag.is_empty() && is_fence_tag(tag) {
                    rest.trim()
                } else {
                    trimmed
                }
            } else {
                trimmed
            }
        }
    }
    if let Some(after_open) = s.strip_prefix("```") {
        if let Some(inner_raw) = after_open.strip_suffix("```") {
            s = strip_fence_inner(inner_raw);
        }
    }
    if s.starts_with('{') && serde_json::from_str::<Value>(s).is_ok_and(|v| v.is_object()) {
        return s.to_owned();
    }
    // Handle prose surrounding a single fenced JSON block (even if JSON string
    // values inside contain escaped markdown code fences).
    if let (Some(open), Some(close)) = (s.find("```"), s.rfind("```")) {
        if open + 3 < close {
            let candidate = strip_fence_inner(&s[open + 3..close]);
            if candidate.starts_with('{')
                && serde_json::from_str::<Value>(candidate).is_ok_and(|v| v.is_object())
            {
                return candidate.to_owned();
            }
        }
    }
    s.to_owned()
}

fn merge_max(slot: &mut Option<u64>, value: u64) {
    *slot = Some(slot.map_or(value, |prev| prev.max(value)));
}

const LOCAL_ERROR_TYPES: &[&str] = &[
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
];

const LOCAL_ERROR_CODES: &[&str] = &[
    "context_length_exceeded",
    "invalid_value",
    "invalid_api_key",
    "model_not_found",
    "rate_limit_exceeded",
    "insufficient_quota",
    "server_error",
    "server_is_overloaded",
    "slow_down",
    "unsupported_parameter",
    "unknown_parameter",
];

fn reasoning_text(obj: &Value) -> Option<&str> {
    obj["reasoning_content"]
        .as_str()
        .filter(|s| !s.is_empty())
        .or_else(|| obj["reasoning"].as_str().filter(|s| !s.is_empty()))
}

fn classify_local_error(
    err: &Value,
    is_colab: bool,
) -> (
    Option<&'static str>,
    Option<&'static str>,
    Option<String>,
    Option<String>,
) {
    let raw_type = err.get("type").and_then(Value::as_str);
    let raw_code = err.get("code").and_then(Value::as_str);
    let http_code = err.get("code").and_then(Value::as_u64);
    let raw_msg = err
        .get("message")
        .and_then(Value::as_str)
        .or_else(|| err.as_str());

    let is_context_overflow = raw_type == Some("exceed_context_size_error")
        || raw_code == Some("context_length_exceeded")
        || raw_code == Some("exceed_context_size_error")
        || raw_msg.is_some_and(http_error::is_context_length_exceeded_message);
    if is_context_overflow {
        return (
            Some("invalid_request_error"),
            Some("context_length_exceeded"),
            None,
            None,
        );
    }

    if is_colab {
        let is_colab_quota_exhausted = raw_type == Some("compute_units_exhausted")
            || raw_code == Some("compute_units_exhausted")
            || raw_msg.is_some_and(http_error::is_colab_quota_exhausted_message);
        if is_colab_quota_exhausted {
            return (
                Some("insufficient_quota"),
                Some("insufficient_quota"),
                None,
                None,
            );
        }
    }

    let (mut error_type, mut error_type_sha256) = match raw_type {
        Some("unavailable_error" | "ServiceUnavailableError" | "EngineDeadError") => {
            (Some("service_unavailable_error"), None)
        }
        Some("runtime_disconnected" | "colab_runtime_disconnected" | "proxy_error")
            if is_colab =>
        {
            (Some("service_unavailable_error"), None)
        }
        Some("BadRequestError" | "bad_request_error") => (Some("invalid_request_error"), None),
        Some("NotFoundError") => (Some("not_found_error"), None),
        Some("InternalServerError") => (Some("server_error"), None),
        Some(t) => match LOCAL_ERROR_TYPES.iter().copied().find(|l| *l == t) {
            Some(label) => (Some(label), None),
            None => (Some("unrecognized"), Some(digest(t.as_bytes()))),
        },
        None => match http_code {
            Some(400 | 422) => (Some("invalid_request_error"), None),
            Some(401) => (Some("authentication_error"), None),
            Some(403) => (Some("permission_error"), None),
            Some(404) => (Some("not_found_error"), None),
            Some(413) => (Some("request_too_large"), None),
            Some(429) => (Some("rate_limit_error"), None),
            Some(502 | 503) => (Some("service_unavailable_error"), None),
            Some(500..=599) => (Some("server_error"), None),
            _ => (Some("unrecognized"), None),
        },
    };

    let (error_code, error_code_sha256) = match raw_code {
        Some(c) => match LOCAL_ERROR_CODES.iter().copied().find(|l| *l == c) {
            Some(label) => (Some(label), None),
            None => (Some("unrecognized"), Some(digest(c.as_bytes()))),
        },
        None => (None, None),
    };

    if is_colab
        && error_code != Some("insufficient_quota")
        && error_type != Some("insufficient_quota")
    {
        if raw_msg.is_some_and(http_error::is_colab_auth_error_message) {
            error_type = Some("authentication_error");
            error_type_sha256 = None;
        } else if raw_msg.is_some_and(http_error::is_colab_permission_error_message) {
            error_type = Some("permission_error");
            error_type_sha256 = None;
        } else if error_type != Some("authentication_error")
            && error_type != Some("permission_error")
            && raw_msg.is_some_and(http_error::is_colab_runtime_disconnected_message)
        {
            error_type = Some("service_unavailable_error");
            error_type_sha256 = None;
        }
    }

    (error_type, error_code, error_type_sha256, error_code_sha256)
}

pub(super) struct ChatCompletions {
    profile_id: &'static str,
    model: String,
    reported_model: Option<String>,
    id: Option<String>,
    line: Vec<u8>,
    data: Vec<u8>,
    saw_data: bool,
    frame_bytes: usize,
    observed: u64,
    events: u64,
    substantive_events: u64,
    content: String,
    reasoning: String,
    finish_reason: Option<String>,
    saw_done: bool,
    usage: Usage,
    measured_tok_s: Option<f64>,
    diagnostic: Option<StreamDiagnostic>,
    remote_error_event: Option<Vec<u8>>,
    public_reply: Option<super::reply_progress::Projection>,
}

impl ChatCompletions {
    pub(super) fn new(
        model: &str,
        cancellation: &Cancellation,
        invocation: &str,
        effort: &str,
    ) -> Self {
        let public_reply = cancellation
            .reply
            .as_ref()
            .and_then(|reply| reply.bind(invocation, effort));
        Self {
            profile_id: AccessMode::LocalLlm.profile(),
            model: model.into(),
            reported_model: None,
            id: None,
            line: Vec::new(),
            data: Vec::new(),
            saw_data: false,
            frame_bytes: 0,
            observed: 0,
            events: 0,
            substantive_events: 0,
            content: String::new(),
            reasoning: String::new(),
            finish_reason: None,
            saw_done: false,
            usage: Usage::default(),
            measured_tok_s: None,
            diagnostic: None,
            remote_error_event: None,
            public_reply,
        }
    }

    pub(super) fn set_profile_id(&mut self, profile_id: &'static str) {
        self.profile_id = profile_id;
    }

    fn is_colab(&self) -> bool {
        self.profile_id == AccessMode::ColabCli.profile()
    }

    pub(super) fn error_event(&self) -> Option<&[u8]> {
        self.remote_error_event.as_deref()
    }

    pub(super) fn substantive_progress(&self) -> u64 {
        self.substantive_events
    }

    fn limit(&mut self, stage: &'static str, field: &'static str) -> Failure {
        self.diagnostic = Some(StreamDiagnostic {
            stage,
            event_index: Some(self.events.saturating_add(1)),
            event_type: None,
            event_type_sha256: None,
            remote_error_type: None,
            remote_error_code: None,
            remote_error_type_sha256: None,
            remote_error_code_sha256: None,
            incomplete_reason: None,
            incomplete_reason_sha256: None,
            item_status: None,
            rule: "resource_limit",
            field: Some(field),
        });
        Failure::Limit
    }

    fn protocol(&mut self, stage: &'static str, rule: &'static str) -> Failure {
        self.diagnostic = Some(StreamDiagnostic {
            stage,
            event_index: Some(self.events),
            event_type: None,
            event_type_sha256: None,
            remote_error_type: None,
            remote_error_code: None,
            remote_error_type_sha256: None,
            remote_error_code_sha256: None,
            incomplete_reason: None,
            incomplete_reason_sha256: None,
            item_status: None,
            rule,
            field: None,
        });
        Failure::Protocol
    }

    pub(super) fn push(&mut self, bytes: &[u8]) -> Result<(), Failure> {
        self.observed = self
            .observed
            .checked_add(bytes.len() as u64)
            .ok_or(Failure::Unrepresentable)?;
        if self.observed > sse::MAX_STREAM_BYTES as u64 {
            return Err(self.limit("sse_frame", "stream_bytes"));
        }
        for &byte in bytes {
            self.frame_bytes += 1;
            if self.frame_bytes > sse::MAX_FRAME_BYTES {
                return Err(self.limit("sse_frame", "frame_bytes"));
            }
            if byte != b'\n' {
                self.line.push(byte);
                continue;
            }
            let mut line = std::mem::take(&mut self.line);
            if line.last() == Some(&b'\r') {
                line.pop();
            }
            if line.is_empty() {
                if self.saw_data {
                    let data = std::mem::take(&mut self.data);
                    self.saw_data = false;
                    self.consume_frame(data)?;
                }
                self.frame_bytes = 0;
            } else if let Some(rest) = line.strip_prefix(b"data:") {
                if !self.data.is_empty() {
                    self.data.push(b'\n');
                }
                self.data
                    .extend_from_slice(rest.strip_prefix(b" ").unwrap_or(rest));
                self.saw_data = true;
            } else if line.starts_with(b":")
                || line.starts_with(b"event:")
                || line.starts_with(b"id:")
                || line.starts_with(b"retry:")
            {
                // SSE comments/metadata lines are harmless in Chat Completions streams.
            } else {
                return Err(self.protocol("sse_frame", "invalid_sse_line"));
            }
        }
        Ok(())
    }

    fn consume_frame(&mut self, raw: Vec<u8>) -> Result<(), Failure> {
        let trimmed = std::str::from_utf8(&raw)
            .map_err(|_| self.protocol("sse_frame", "frame_invalid_utf8"))?
            .trim();
        if trimmed.is_empty() {
            return Ok(());
        }
        if self.saw_done {
            return Err(self.protocol("event", "event_after_completion"));
        }
        if trimmed == "[DONE]" {
            self.saw_done = true;
            return Ok(());
        }
        self.events = self.events.checked_add(1).ok_or(Failure::Unrepresentable)?;
        let v: Value = serde_json::from_str(trimmed)
            .map_err(|_| self.protocol("event", "invalid_json_chunk"))?;
        if !v.is_object() {
            return Err(self.protocol("event", "invalid_json_chunk"));
        }

        if let Some(err) = v.get("error").filter(|e| !e.is_null()) {
            self.remote_error_event = Some(raw);
            let (remote_error_type, remote_error_code, remote_error_type_sha256, remote_error_code_sha256) =
                classify_local_error(err, self.is_colab());
            self.diagnostic = Some(StreamDiagnostic {
                stage: "event",
                event_index: Some(self.events),
                event_type: Some("error"),
                event_type_sha256: None,
                remote_error_type,
                remote_error_code,
                remote_error_type_sha256,
                remote_error_code_sha256,
                incomplete_reason: None,
                incomplete_reason_sha256: None,
                item_status: None,
                rule: "provider_error",
                field: None,
            });
            return Err(Failure::RemoteFailure);
        }

        if self.id.is_none() {
            if let Some(id) = v["id"].as_str().filter(|s| !s.is_empty()) {
                self.id = Some(id.to_owned());
            }
        }
        if let Some(m) = v["model"].as_str().filter(|s| identifier(s)) {
            self.reported_model = Some(m.to_owned());
        }

        let mut made_progress = false;

        if let Some(choices) = v["choices"].as_array() {
            if let Some(choice) = choices.first() {
                if let Some(delta) = choice.get("delta").filter(|v| v.is_object()) {
                    if delta
                        .get("refusal")
                        .and_then(Value::as_str)
                        .is_some_and(|s| !s.is_empty())
                    {
                        self.diagnostic = Some(StreamDiagnostic {
                            stage: "event",
                            event_index: Some(self.events),
                            event_type: None,
                            event_type_sha256: None,
                            remote_error_type: None,
                            remote_error_code: None,
                            remote_error_type_sha256: None,
                            remote_error_code_sha256: None,
                            incomplete_reason: None,
                            incomplete_reason_sha256: None,
                            item_status: None,
                            rule: "remote_refusal",
                            field: Some("refusal"),
                        });
                        return Err(Failure::RemoteFailure);
                    }
                    if let Some(piece) = reasoning_text(delta) {
                        made_progress = true;
                        if self.reasoning.len().saturating_add(piece.len())
                            <= sse::MAX_CARRIER_TEXT_BYTES
                        {
                            self.reasoning.push_str(piece);
                        }
                    }
                    if let Some(piece) = delta["content"].as_str() {
                        if !piece.is_empty() {
                            made_progress = true;
                            if self
                                .content
                                .len()
                                .checked_add(piece.len())
                                .is_none_or(|len| len > sse::MAX_CARRIER_TEXT_BYTES)
                            {
                                return Err(self.limit("event", "carrier_text_bytes"));
                            }
                            self.content.push_str(piece);
                            if let Some(pub_reply) = &mut self.public_reply {
                                pub_reply.observe_item(0, &self.content, false);
                            }
                        }
                    }
                } else if let Some(msg) = choice.get("message").filter(|v| v.is_object()) {
                    if msg
                        .get("refusal")
                        .and_then(Value::as_str)
                        .is_some_and(|s| !s.is_empty())
                    {
                        self.diagnostic = Some(StreamDiagnostic {
                            stage: "event",
                            event_index: Some(self.events),
                            event_type: None,
                            event_type_sha256: None,
                            remote_error_type: None,
                            remote_error_code: None,
                            remote_error_type_sha256: None,
                            remote_error_code_sha256: None,
                            incomplete_reason: None,
                            incomplete_reason_sha256: None,
                            item_status: None,
                            rule: "remote_refusal",
                            field: Some("refusal"),
                        });
                        return Err(Failure::RemoteFailure);
                    }
                    if let Some(piece) = reasoning_text(msg) {
                        made_progress = true;
                        if self.reasoning.is_empty()
                            && piece.len() <= sse::MAX_CARRIER_TEXT_BYTES
                        {
                            self.reasoning.push_str(piece);
                        }
                    }
                    if let Some(piece) = msg["content"].as_str() {
                        if !piece.is_empty() {
                            made_progress = true;
                            if self.content.is_empty() {
                                if piece.len() > sse::MAX_CARRIER_TEXT_BYTES {
                                    return Err(self.limit("event", "carrier_text_bytes"));
                                }
                                self.content.push_str(piece);
                            }
                        }
                    }
                }
                if let Some(reason) = choice["finish_reason"].as_str().filter(|s| !s.is_empty()) {
                    made_progress = true;
                    self.finish_reason = Some(reason.to_owned());
                }
            }
        }

        if let Some(usage) = v.get("usage").filter(|u| u.is_object()) {
            made_progress = true;
            if let Some(n) = usage["prompt_tokens"].as_u64() {
                self.usage.input_tokens = Some(n);
            }
            if let Some(n) = usage["completion_tokens"].as_u64() {
                self.usage.output_tokens = Some(n);
            }
            if let Some(n) = usage["total_tokens"].as_u64() {
                self.usage.total_tokens = Some(n);
            }
            if let Some(n) = usage["prompt_tokens_details"]["cached_tokens"].as_u64() {
                merge_max(&mut self.usage.cached_input_tokens, n);
            }
            if let Some(n) = usage["completion_tokens_details"]["reasoning_tokens"].as_u64() {
                self.usage.reasoning_tokens = Some(n);
            }
        }

        // Capture llama-server native timings for real tok/s telemetry, KV cache count,
        // and token-count fallback when `usage` is omitted.
        if let Some(timings) = v.get("timings").filter(|t| t.is_object()) {
            made_progress = true;
            let cache_n = timings["cache_n"].as_u64();
            if let Some(c) = cache_n {
                merge_max(&mut self.usage.cached_input_tokens, c);
            }
            if self.usage.input_tokens.is_none() {
                let prompt_n = timings["prompt_n"].as_u64();
                if prompt_n.is_some() || cache_n.is_some() {
                    self.usage.input_tokens = Some(
                        prompt_n.unwrap_or(0).saturating_add(cache_n.unwrap_or(0)),
                    );
                }
            }
            if self.usage.output_tokens.is_none() {
                if let Some(predicted_n) = timings["predicted_n"].as_u64() {
                    self.usage.output_tokens = Some(predicted_n);
                }
            }
            if let Some(tps) = timings["predicted_per_second"].as_f64() {
                if tps.is_finite() && tps > 0.0 {
                    self.measured_tok_s = Some(tps);
                }
            }
        }

        if made_progress {
            self.substantive_events = self.substantive_events.saturating_add(1);
        }

        Ok(())
    }

    pub(super) fn finish(&mut self) -> Result<String, Failure> {
        // Flush trailing frame if server closed without a final blank line; reject garbage.
        if !self.line.is_empty() {
            let mut line = std::mem::take(&mut self.line);
            if line.last() == Some(&b'\r') {
                line.pop();
            }
            if let Some(rest) = line.strip_prefix(b"data:") {
                if !self.data.is_empty() {
                    self.data.push(b'\n');
                }
                self.data
                    .extend_from_slice(rest.strip_prefix(b" ").unwrap_or(rest));
                self.saw_data = true;
            } else if line.is_empty()
                || line.starts_with(b":")
                || line.starts_with(b"event:")
                || line.starts_with(b"id:")
                || line.starts_with(b"retry:")
            {
                // Harmless trailing SSE comment/metadata line before EOF.
            } else {
                return Err(self.protocol("sse_frame", "invalid_sse_line"));
            }
        }
        if self.saw_data {
            let data = std::mem::take(&mut self.data);
            self.saw_data = false;
            self.consume_frame(data)?;
        }

        match self.finish_reason.as_deref() {
            Some("stop") => {}
            None if self.saw_done => {}
            None => {
                return Err(self.protocol("stream_eof", "eof_unfinished_or_uncompleted"));
            }
            Some("length") => {
                self.diagnostic = Some(StreamDiagnostic {
                    stage: "stream_eof",
                    event_index: Some(self.events),
                    event_type: None,
                    event_type_sha256: None,
                    remote_error_type: None,
                    remote_error_code: None,
                    remote_error_type_sha256: None,
                    remote_error_code_sha256: None,
                    incomplete_reason: Some("max_output_tokens"),
                    incomplete_reason_sha256: None,
                    item_status: None,
                    rule: "finish_reason_length",
                    field: Some("finish_reason"),
                });
                return Err(Failure::RemoteFailure);
            }
            Some("content_filter") => {
                self.diagnostic = Some(StreamDiagnostic {
                    stage: "stream_eof",
                    event_index: Some(self.events),
                    event_type: None,
                    event_type_sha256: None,
                    remote_error_type: None,
                    remote_error_code: None,
                    remote_error_type_sha256: None,
                    remote_error_code_sha256: None,
                    incomplete_reason: Some("content_filter"),
                    incomplete_reason_sha256: None,
                    item_status: None,
                    rule: "finish_reason_content_filter",
                    field: Some("finish_reason"),
                });
                return Err(Failure::RemoteFailure);
            }
            Some(_) => {
                self.diagnostic = Some(StreamDiagnostic {
                    stage: "stream_eof",
                    event_index: Some(self.events),
                    event_type: None,
                    event_type_sha256: None,
                    remote_error_type: None,
                    remote_error_code: None,
                    remote_error_type_sha256: None,
                    remote_error_code_sha256: None,
                    incomplete_reason: None,
                    incomplete_reason_sha256: None,
                    item_status: None,
                    rule: "finish_reason_unsupported",
                    field: Some("finish_reason"),
                });
                return Err(Failure::RemoteFailure);
            }
        }

        let normalized = normalize_carrier_json(&self.content);
        if normalized.is_empty() {
            return Err(self.protocol("stream_eof", "empty_local_response"));
        }
        if let Some(pub_reply) = &mut self.public_reply {
            pub_reply.terminal(&normalized);
        }
        self.content = normalized.clone();
        Ok(normalized)
    }

    pub(super) fn receipt(&self, r: &mut AttemptReceipt, failed: bool) {
        r.stream_bytes_observed = self.observed;
        r.event_count = self.events;
        let completed = !failed
            && !self.content.is_empty()
            && (self.finish_reason.as_deref() == Some("stop")
                || (self.finish_reason.is_none() && self.saw_done));
        r.response_completed = completed;
        r.reported_terminal_status = match self.finish_reason.as_deref() {
            Some("stop") => Some(ReportedTerminalStatus::Completed),
            Some("length" | "content_filter") => Some(ReportedTerminalStatus::Incomplete),
            Some(_) => Some(ReportedTerminalStatus::Failed),
            None if completed => Some(ReportedTerminalStatus::Completed),
            None => None,
        };
        r.stream_diagnostic = self.diagnostic.clone();
        r.response_id = self.id.as_deref().and_then(RetainedResponseId::from_wire);
        r.response_id_sha256 = self.id.as_ref().map(|id| digest(id.as_bytes()));
        // Bind to exact requested model when local server returned matching alias or omitted model name.
        // External single-model servers may report a `.gguf` filename while serving our requested alias;
        // any differing server-reported model is preserved in `stream_progress["server_reported_model"]`.
        r.reported_model = if completed {
            match self.reported_model.as_deref() {
                Some(m) if m == self.model => Some(m.to_owned()),
                _ => Some(self.model.clone()),
            }
        } else {
            self.reported_model.clone()
        };
        let mut usage = self.usage.clone();
        if let (Some(cached), Some(input)) = (usage.cached_input_tokens, usage.input_tokens) {
            if cached > input {
                usage.cached_input_tokens = Some(input);
            }
        }
        if usage.total_tokens.is_none() {
            if let (Some(input), Some(output)) = (usage.input_tokens, usage.output_tokens) {
                usage.total_tokens = input.checked_add(output);
            }
        }
        if self.is_colab() || r.audit.transport_profile == AccessMode::ColabCli.profile() {
            usage.actual_cost_microusd = None;
        } else if self.profile_id == AccessMode::LocalLlm.profile()
            && (completed || usage.input_tokens.is_some() || usage.output_tokens.is_some())
        {
            usage.actual_cost_microusd = Some(0);
        }
        r.usage = usage;
        let safe_finish_reason = self.finish_reason.as_deref().map(|reason| match reason {
            "stop" => "stop",
            "length" => "length",
            "content_filter" => "content_filter",
            "tool_calls" => "tool_calls",
            "function_call" => "function_call",
            _ => "unrecognized",
        });
        let mut progress = json!({
            "profile": "provider-stream-progress-v1",
            "wire": "chat_completions",
            "response_completed": completed,
            "finish_reason": safe_finish_reason,
            "content_bytes": self.content.len(),
            "measured_decode_tok_s": self.measured_tok_s,
            "saw_done": self.saw_done,
        });
        if let Some(reported) = self
            .reported_model
            .as_deref()
            .filter(|m| *m != self.model)
        {
            progress["server_reported_model"] = json!(reported);
        }
        r.stream_progress = Some(progress);
        if completed {
            r.private_output_items = Some(RetainedOutputItems::capture_chat_completions(
                &self.content,
                (!self.reasoning.is_empty()).then_some(self.reasoning.as_str()),
            ));
        }
    }
}
