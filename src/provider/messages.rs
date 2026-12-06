//! Native Messages wire handling. Provider events remain native evidence;
//! they are never rewritten as fictitious Responses events.
use super::*;
use std::collections::{BTreeMap, BTreeSet};

pub(super) const TOOL: &str = "submit_decision";

fn validate_boundary(prompt: &str, boundary: Option<usize>) -> Result<(), Failure> {
    if boundary.is_some_and(|n| n == 0 || n >= prompt.len() || !prompt.is_char_boundary(n)) {
        return Err(Failure::Configuration);
    }
    Ok(())
}

fn user_message(text: &str, images: &[ImageInput]) -> Result<Value, Failure> {
    let mut content = vec![json!({"type":"text", "text":text})];
    for image in images {
        let (media_type, data) = image.image_url.strip_prefix("data:")
            .and_then(|url| url.split_once(";base64,")).ok_or(Failure::Configuration)?;
        content.push(json!({"type":"image", "source":{"type":"base64","media_type":media_type,"data":data}}));
    }
    Ok(json!({"role":"user","content":content}))
}

pub(super) fn current(prompt: &str, boundary: Option<usize>, images: &[ImageInput]) -> Result<Value, Failure> {
    validate_boundary(prompt, boundary)?;
    let changing = boundary.map(|n| &prompt[n..]).unwrap_or(prompt);
    user_message(changing, images)
}

pub(super) fn body(profile: &WireProfile, model: &str, effort: &str, prompt: &str,
    boundary: Option<usize>, images: &[ImageInput], history: Option<&InputHistory>,
    schema: &Value, max_output_tokens: Option<u64>) -> Result<Value, Failure> {
    let max = max_output_tokens.filter(|n| *n > 0).ok_or(Failure::Configuration)?;
    validate_boundary(prompt, boundary)?;
    let system = if let Some(n) = boundary {
        json!([
            {"type": "text", "text": profile.instructions},
            {"type": "text", "text": &prompt[..n], "cache_control": {"type": "ephemeral"}},
        ])
    } else {
        json!([
            {"type": "text", "text": profile.instructions, "cache_control": {"type": "ephemeral"}},
        ])
    };
    let mut messages = history.map(|h| h.items(model, profile)).transpose()?.unwrap_or_default();
    if let Some(last_block) = messages
        .last_mut()
        .and_then(|msg| msg.get_mut("content"))
        .and_then(Value::as_array_mut)
        .and_then(|blocks| blocks.last_mut())
        .and_then(Value::as_object_mut)
    {
        last_block.insert("cache_control".into(), json!({"type": "ephemeral"}));
    }
    messages.push(current(prompt, boundary, images)?);
    let mut body = json!({"model":model,"stream":true,"max_tokens":max,
        "system":system,"messages":messages,
        "tools":[{"name":TOOL,"description":"Return the complete decision JSON. This response carrier executes no operation.","input_schema":schema}],
        "tool_choice":{"type":"tool","name":TOOL,"disable_parallel_tool_use":true}});
    if effort != "default" { body["output_config"] = json!({"effort":effort}); }
    Ok(body)
}

/// Historical pre-caching `anthropic_messages_v1` request format for audit verification
/// of receipts recorded before prompt caching was enabled.
pub(super) fn body_legacy_v1(profile: &WireProfile, model: &str, effort: &str, prompt: &str,
    boundary: Option<usize>, images: &[ImageInput], history: Option<&InputHistory>,
    schema: &Value, max_output_tokens: Option<u64>) -> Result<Value, Failure> {
    let max = max_output_tokens.filter(|n| *n > 0).ok_or(Failure::Configuration)?;
    validate_boundary(prompt, boundary)?;
    let mut messages = history.map(|h| h.items(model, profile)).transpose()?.unwrap_or_default();
    messages.push(user_message(prompt, images)?);
    let mut body = json!({"model":model,"stream":true,"max_tokens":max,
        "system":profile.instructions,"messages":messages,
        "tools":[{"name":TOOL,"description":"Return the complete decision JSON. This response carrier executes no operation.","input_schema":schema}],
        "tool_choice":{"type":"tool","name":TOOL,"disable_parallel_tool_use":true}});
    if effort != "default" { body["output_config"] = json!({"effort":effort}); }
    Ok(body)
}

/// Older receipts keep the parsed tool input but cannot establish its original byte encoding.
pub(super) fn retained_decision_matches(items: &Value, expected: &[u8]) -> Option<bool> {
    let Some(output) = items["terminal_output"].as_array() else { return Some(false) };
    let mut calls = output.iter().filter(|block| block["type"] == "tool_use");
    let Some(call) = calls.next() else { return Some(false) };
    if items["format"] != output_items::MESSAGES_FORMAT || calls.next().is_some()
        || !items["completed_item_events"].as_object().is_some_and(serde_json::Map::is_empty)
        || !output.iter().all(|block| matches!(block["type"].as_str(),
            Some("tool_use" | "text" | "thinking" | "redacted_thinking")))
        || call["name"] != TOOL || !call["id"].as_str().is_some_and(identifier)
        || !call["input"].is_object()
        || crate::files::parse_json_unique(expected).ok().as_ref() != Some(&call["input"])
    {
        return Some(false);
    }
    items.get("decision_input_sha256").map(|hash| *hash == digest(expected))
}

pub(super) enum Stream {
    Responses { collector: sse::Collector, model: String },
    Messages(Messages),
    ChatCompletions(chat_completions::ChatCompletions),
}
impl Stream {
    pub fn new(
        settings: &DirectSettings,
        carrier: bool,
        web_search: bool,
        cancellation: &Cancellation,
        invocation: &str,
    ) -> Self {
        if settings.mode == AccessMode::AnthropicApiKey {
            return Self::Messages(Messages::new(&settings.model));
        }
        if settings.mode == AccessMode::LocalLlm {
            return Self::ChatCompletions(chat_completions::ChatCompletions::new(
                &settings.model,
                cancellation,
                invocation,
                &settings.effort,
            ));
        }
        let collector = sse::Collector::new(&settings.model)
            .with_mode(settings.mode)
            .with_decision_carrier(carrier)
            .with_web_search(web_search)
            .with_public_reply(cancellation, invocation, &settings.effort);
        Self::Responses { collector, model: settings.model.clone() }
    }
    pub fn push(&mut self, bytes: &[u8]) -> Result<(), Failure> {
        match self {
            Self::Responses { collector, .. } => collector.push(bytes),
            Self::Messages(c) => c.push(bytes),
            Self::ChatCompletions(c) => c.push(bytes),
        }
    }
    pub fn finish(&mut self) -> Result<String, Failure> {
        match self {
            Self::Responses { collector, .. } => collector.finish(),
            Self::Messages(c) => c.finish(),
            Self::ChatCompletions(c) => c.finish(),
        }
    }
    pub fn error_event(&self) -> Option<&[u8]> {
        match self {
            Self::Responses { collector, .. } => collector.error_event(),
            Self::Messages(c) => c.remote_error_event.as_deref(),
            Self::ChatCompletions(c) => c.error_event(),
        }
    }
    pub fn receipt(&self, r: &mut AttemptReceipt, failed: bool) {
        match self {
            Self::Responses { collector:c, model } => {
                r.stream_bytes_observed = c.observed as u64;
                r.event_count = c.events as u64;
                r.response_completed = c.completed;
                r.reported_terminal_status = c.reported_terminal_status;
                r.stream_diagnostic = c.diagnostic.clone();
                r.response_id = c.retained_response_id();
                r.response_id_sha256 = c.response_id_sha256();
                r.private_output_items = c.retained_output_items.clone();
                r.web_search = c.web_search_receipt();
                r.reported_effort = c.reported_effort.clone();
                r.previous_reported_effort = c.previous_reported_effort.clone();
                r.reported_model = c.completed.then(|| model.clone());
                r.usage = c.usage.clone();
                r.stream_progress = Some(c.progress_receipt());
            }
            Self::Messages(c) => {
                r.stream_bytes_observed = c.observed;
                r.event_count = c.events;
                r.response_completed = c.stopped && c.stop_reason.as_deref() == Some("tool_use");
                r.reported_terminal_status = c.stop_reason.as_ref().map(|reason| if reason == "tool_use" {
                    ReportedTerminalStatus::Completed
                } else { ReportedTerminalStatus::Incomplete });
                r.stream_diagnostic = c.diagnostic.clone();
                r.response_id = c.id.as_deref().and_then(RetainedResponseId::from_wire);
                r.response_id_sha256 = c.id.as_ref().map(|id| digest(id.as_bytes()));
                r.reported_model = c.reported_model.clone();
                r.usage = c.usage.clone();
                r.stream_progress = failed.then(|| c.progress_receipt());
                if r.response_completed && c.closed.len() == c.blocks.len() {
                    let raw = c.raw_inputs.values().next().filter(|_| c.raw_inputs.len() == 1);
                    r.private_output_items = Some(RetainedOutputItems::capture_messages(
                        c.blocks.values().cloned().collect(), raw.map(String::as_str),
                    ));
                }
            }
            Self::ChatCompletions(c) => c.receipt(r, failed),
        }
    }
}

const ERROR_TYPES: &[&str] = &[
    "overloaded_error",
    "api_error",
    "rate_limit_error",
    "invalid_request_error",
    "authentication_error",
    "permission_error",
    "not_found_error",
    "request_too_large",
    "billing_error",
    "server_error",
    "service_unavailable_error",
    "insufficient_quota",
];

fn sanitize_error_type(value: Option<&Value>) -> (Option<&'static str>, Option<String>) {
    match value {
        None | Some(Value::Null) => (None, None),
        Some(Value::String(s)) => match ERROR_TYPES.iter().copied().find(|label| *label == s.as_str()) {
            Some(label) => (Some(label), None),
            None => (Some("unrecognized"), Some(digest(s.as_bytes()))),
        },
        Some(_) => (Some("non_string"), None),
    }
}

pub(super) struct Messages {
    model: String,
    reported_model: Option<String>,
    id: Option<String>,
    line: Vec<u8>,
    data: Vec<u8>,
    event: Option<String>,
    observed: u64,
    events: u64,
    frame_bytes: usize,
    blocks: BTreeMap<u64, Value>,
    partial: BTreeMap<u64, String>,
    raw_inputs: BTreeMap<u64, String>,
    closed: BTreeSet<u64>,
    stop_reason: Option<String>,
    stopped: bool,
    raw_input_tokens: Option<u64>,
    raw_output_tokens: Option<u64>,
    raw_cache_read_tokens: Option<u64>,
    raw_cache_write_tokens: Option<u64>,
    usage: Usage,
    diagnostic: Option<StreamDiagnostic>,
    remote_error_event: Option<Vec<u8>>,
}
impl Messages {
    fn progress_receipt(&self) -> Value {
        let items: Vec<_> = self.blocks.iter().map(|(index, block)| {
            let kind = match block["type"].as_str() {
                Some("tool_use") => "decision",
                Some("text") => "message",
                Some("thinking" | "redacted_thinking") => "reasoning",
                _ => "unsupported",
            };
            let mut item = json!({"index":index,"kind":kind,"closed":self.closed.contains(index)});
            if kind == "decision" {
                item["partial_input_bytes"] = json!(self.partial.get(index).map(String::len));
                item["complete_input_bytes"] = json!(self.raw_inputs.get(index).map(String::len));
            } else if kind == "message" {
                item["text_bytes"] = json!(block["text"].as_str().map(str::len));
            }
            item
        }).collect();
        json!({"profile":"provider-stream-progress-v1","wire":"messages","items":items,
            "buffered_line_bytes":self.line.len(),"buffered_data_bytes":self.data.len()})
    }

    fn new(model: &str) -> Self {
        Self { model:model.into(), reported_model:None, id:None, line:vec![], data:vec![], event:None,
            observed:0, events:0, frame_bytes:0, blocks:BTreeMap::new(), partial:BTreeMap::new(), raw_inputs:BTreeMap::new(), closed:BTreeSet::new(),
            stop_reason:None, stopped:false,
            raw_input_tokens:None, raw_output_tokens:None, raw_cache_read_tokens:None, raw_cache_write_tokens:None,
            usage:Usage::default(),
            diagnostic:None, remote_error_event:None }
    }
    fn limit(&mut self, stage: &'static str, event_type: Option<&'static str>, field: &'static str) -> Failure {
        let event_index = if stage == "sse_frame" {
            self.events.saturating_add(1)
        } else {
            self.events
        };
        self.diagnostic = Some(StreamDiagnostic {
            stage,
            event_index: Some(event_index),
            event_type,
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
    fn push(&mut self, bytes: &[u8]) -> Result<(), Failure> {
        self.observed = self.observed.checked_add(bytes.len() as u64).ok_or(Failure::Unrepresentable)?;
        if self.observed > sse::MAX_STREAM_BYTES as u64 {
            return Err(self.limit("sse_frame", None, "stream_bytes"));
        }
        for &byte in bytes {
            self.frame_bytes += 1;
            if self.frame_bytes > sse::MAX_FRAME_BYTES {
                return Err(self.limit("sse_frame", None, "frame_bytes"));
            }
            if byte != b'\n' { self.line.push(byte); continue; }
            let mut line = std::mem::take(&mut self.line);
            if line.last() == Some(&b'\r') { line.pop(); }
            if line.is_empty() {
                if !self.data.is_empty() {
                    let data = std::mem::take(&mut self.data);
                    let value = crate::files::parse_json_unique(&data).map_err(|_| Failure::Protocol)?;
                    if self.event.as_deref().is_some_and(|event| value["type"].as_str() != Some(event)) { return Err(Failure::Protocol); }
                    self.consume(value, data)?;
                }
                self.event = None;
                self.frame_bytes = 0;
            } else if let Some(data) = line.strip_prefix(b"data:") {
                if !self.data.is_empty() { self.data.push(b'\n'); }
                self.data.extend_from_slice(data.strip_prefix(b" ").unwrap_or(data));
            } else if let Some(event) = line.strip_prefix(b"event:") {
                self.event = Some(std::str::from_utf8(event.strip_prefix(b" ").unwrap_or(event)).map_err(|_| Failure::Protocol)?.into());
            } else if !line.starts_with(b":") && !line.starts_with(b"id:") && !line.starts_with(b"retry:") {
                return Err(Failure::Protocol);
            }
        }
        Ok(())
    }
    fn observe_error(&mut self, v: &Value, raw: Vec<u8>) {
        self.remote_error_event = Some(raw);
        let error_type = v
            .get("error")
            .filter(|error| error.is_object())
            .and_then(|error| error.get("type"));
        let (remote_error_type, remote_error_type_sha256) = sanitize_error_type(error_type);
        self.diagnostic = Some(StreamDiagnostic {
            stage: "event",
            event_index: Some(self.events),
            event_type: Some("error"),
            event_type_sha256: None,
            remote_error_type,
            remote_error_code: None,
            remote_error_type_sha256,
            remote_error_code_sha256: None,
            incomplete_reason: None,
            incomplete_reason_sha256: None,
            item_status: None,
            rule: "provider_error",
            field: None,
        });
    }
    fn consume(&mut self, v: Value, raw: Vec<u8>) -> Result<(), Failure> {
        self.events = self.events.checked_add(1).ok_or(Failure::Unrepresentable)?;
        let kind = v["type"].as_str().ok_or(Failure::Protocol)?;
        if kind == "ping" { return Ok(()); }
        if self.stopped { return Err(Failure::Protocol); }
        match kind {
            "error" => {
                self.observe_error(&v, raw);
                return Err(Failure::RemoteFailure);
            }
            "message_start" => {
                if self.id.is_some() || v["message"]["role"] != "assistant" || v["message"]["type"] != "message"
                    || !v["message"]["content"].as_array().is_some_and(Vec::is_empty) { return Err(Failure::Protocol); }
                self.id = Some(v["message"]["id"].as_str().filter(|s| RetainedResponseId::from_wire(s).is_some()).ok_or(Failure::Protocol)?.into());
                let model = v["message"]["model"].as_str().filter(|s| identifier(s)).ok_or(Failure::Protocol)?;
                self.reported_model = Some(model.into());
                if model != self.model { return Err(Failure::ReportedModelMismatch); }
                self.observe_usage(&v["message"]["usage"])?;
            }
            "content_block_start" => {
                if self.id.is_none() || self.stop_reason.is_some() { return Err(Failure::Protocol); }
                let index = v["index"].as_u64().ok_or(Failure::Protocol)?;
                if index != self.blocks.len() as u64 || self.blocks.len() != self.closed.len() { return Err(Failure::Protocol); }
                let block = &v["content_block"];
                match block["type"].as_str() {
                    Some("tool_use") if block["name"] == TOOL && block["id"].as_str().is_some_and(identifier)
                        && block["input"].as_object().is_some_and(serde_json::Map::is_empty) => { self.partial.insert(index, String::new()); }
                    Some("text" | "thinking" | "redacted_thinking") => {
                        if ["text", "thinking", "signature"]
                            .into_iter()
                            .any(|field| block[field].as_str().is_some_and(|s| s.len() > sse::MAX_CARRIER_TEXT_BYTES))
                        {
                            return Err(self.limit("event", Some("content_block_start"), "carrier_text_bytes"));
                        }
                    }
                    _ => return Err(Failure::RemoteFailure),
                }
                self.blocks.insert(index, block.clone());
            }
            "content_block_delta" => {
                let index = v["index"].as_u64().ok_or(Failure::Protocol)?;
                if self.closed.contains(&index) { return Err(Failure::Protocol); }
                let (field, part) = match (
                    self.blocks.get(&index).ok_or(Failure::Protocol)?["type"].as_str(),
                    v["delta"]["type"].as_str(),
                ) {
                    (Some("tool_use"), Some("input_json_delta")) => ("", "partial_json"),
                    (Some("text"), Some("text_delta")) => ("text", "text"),
                    (Some("thinking"), Some("thinking_delta")) => ("thinking", "thinking"),
                    (Some("thinking"), Some("signature_delta")) => ("signature", "signature"),
                    _ => return Err(Failure::Protocol),
                };
                let piece = v["delta"][part].as_str().ok_or(Failure::Protocol)?;
                if field.is_empty() {
                    let current_len = self.partial.get(&index).ok_or(Failure::Protocol)?.len();
                    if current_len.checked_add(piece.len()).is_none_or(|len| len > sse::MAX_CARRIER_TEXT_BYTES) {
                        return Err(self.limit("event", Some("content_block_delta"), "carrier_text_bytes"));
                    }
                    self.partial.get_mut(&index).ok_or(Failure::Protocol)?.push_str(piece);
                    return Ok(());
                }
                let current_len = self.blocks.get(&index).ok_or(Failure::Protocol)?[field]
                    .as_str()
                    .unwrap_or_default()
                    .len();
                if current_len.checked_add(piece.len()).is_none_or(|len| len > sse::MAX_CARRIER_TEXT_BYTES) {
                    return Err(self.limit("event", Some("content_block_delta"), "carrier_text_bytes"));
                }
                let block = self.blocks.get_mut(&index).ok_or(Failure::Protocol)?;
                let mut text = block[field].as_str().unwrap_or_default().to_owned();
                text.push_str(piece);
                block[field] = text.into();
            }
            "content_block_stop" => {
                let index = v["index"].as_u64().ok_or(Failure::Protocol)?;
                let block = self.blocks.get_mut(&index).ok_or(Failure::Protocol)?;
                if !self.closed.insert(index) { return Err(Failure::Protocol); }
                if let Some(text) = self.partial.remove(&index) {
                    block["input"] = crate::files::parse_json_unique(text.as_bytes()).map_err(|_| Failure::Protocol)?;
                    if !block["input"].is_object() { return Err(Failure::Protocol); }
                    self.raw_inputs.insert(index, text);
                }
            }
            "message_delta" => {
                if self.id.is_none() || self.blocks.len() != self.closed.len() || self.stop_reason.is_some() { return Err(Failure::Protocol); }
                self.stop_reason = Some(v["delta"]["stop_reason"].as_str().ok_or(Failure::Protocol)?.into());
                self.observe_usage(&v["usage"])?;
            }
            "message_stop" => {
                if self.stop_reason.is_none() || self.blocks.len() != self.closed.len() { return Err(Failure::Protocol); }
                self.stopped = true;
            }
            _ => return Err(Failure::Protocol),
        }
        Ok(())
    }
    fn observe_usage(&mut self, usage: &Value) -> Result<(), Failure> {
        if usage.is_null() {
            return Ok(());
        }
        if !usage.is_object() {
            return Err(Failure::Protocol);
        }
        for (name, slot) in [
            ("input_tokens", &mut self.raw_input_tokens),
            ("output_tokens", &mut self.raw_output_tokens),
            ("cache_read_input_tokens", &mut self.raw_cache_read_tokens),
            ("cache_creation_input_tokens", &mut self.raw_cache_write_tokens),
        ] {
            if let Some(value) = usage.get(name).filter(|v| !v.is_null()) {
                *slot = Some(value.as_u64().ok_or(Failure::Protocol)?);
            }
        }
        // Normalize Anthropic's disjoint input/cache counters into the canonical
        // provider invariant: input_tokens includes cached and cache-write tokens,
        // and total_tokens = input_tokens + output_tokens.
        self.usage.cached_input_tokens = self.raw_cache_read_tokens;
        self.usage.cache_write_input_tokens = self.raw_cache_write_tokens;
        self.usage.output_tokens = self.raw_output_tokens;
        self.usage.input_tokens = if self.raw_input_tokens.is_some()
            || self.raw_cache_read_tokens.is_some()
            || self.raw_cache_write_tokens.is_some()
        {
            let total_input = self
                .raw_input_tokens
                .unwrap_or(0)
                .checked_add(self.raw_cache_read_tokens.unwrap_or(0))
                .and_then(|sum| sum.checked_add(self.raw_cache_write_tokens.unwrap_or(0)))
                .ok_or(Failure::Unrepresentable)?;
            Some(total_input)
        } else {
            None
        };
        self.usage.total_tokens = match (self.usage.input_tokens, self.usage.output_tokens) {
            (Some(input), Some(output)) => {
                Some(input.checked_add(output).ok_or(Failure::Unrepresentable)?)
            }
            _ => None,
        };
        Ok(())
    }
    fn finish(&mut self) -> Result<String, Failure> {
        if !self.line.is_empty() || !self.data.is_empty() || self.event.is_some() || !self.stopped {
            self.diagnostic = Some(StreamDiagnostic {
                stage: "stream_eof",
                event_index: None,
                event_type: None,
                event_type_sha256: None,
                remote_error_type: None,
                remote_error_code: None,
                remote_error_type_sha256: None,
                remote_error_code_sha256: None,
                incomplete_reason: None,
                incomplete_reason_sha256: None,
                item_status: None,
                rule: "eof_unfinished_or_uncompleted",
                field: None,
            });
            return Err(Failure::Protocol);
        }
        if self.stop_reason.as_deref() != Some("tool_use") { return Err(Failure::RemoteFailure); }
        let mut tools = self.blocks.iter().filter(|(_,v)| v["type"] == "tool_use");
        let (index, _) = tools.next().ok_or(Failure::Protocol)?;
        if tools.next().is_some() { return Err(Failure::Protocol); }
        self.raw_inputs.get(index).cloned().ok_or(Failure::Protocol)
    }
}
