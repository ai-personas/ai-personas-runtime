use super::{Failure, ReportedTerminalStatus, RetainedResponseId, StreamDiagnostic, StreamStatusObservation, Usage};
use crate::files::{parse_json_unique, JsonProfileError};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

/// Defensive local ceilings on a single streaming provider response.
/// Far above any valid decision JSON or normal SSE stream, while stopping
/// runaway output or reasoning repetition locally instead of waiting for
/// remote gateway timeouts.
pub(super) const MAX_CARRIER_TEXT_BYTES: usize = 256 * 1024;
pub(super) const MAX_STREAM_BYTES: usize = 16 * 1024 * 1024;
pub(super) const MAX_FRAME_BYTES: usize = 2 * 1024 * 1024;

#[derive(Clone, Copy)]
struct StreamFailure {
    failure: Failure,
    rule: &'static str,
    field: Option<&'static str>,
}
impl From<Failure> for StreamFailure {
    fn from(failure: Failure) -> Self {
        Self {
            failure,
            rule: match failure {
                Failure::Limit => "resource_limit",
                Failure::Unrepresentable => "observed_count_unrepresentable",
                Failure::RemoteFailure => "remote_or_unsupported_output",
                Failure::ReportedModelMismatch => "reported_model_mismatch",
                Failure::ReportedEffortMismatch => "reported_effort_mismatch",
                _ => "stream_failure",
            },
            field: None,
        }
    }
}
fn protocol(rule: &'static str) -> StreamFailure {
    StreamFailure {
        failure: Failure::Protocol,
        rule,
        field: None,
    }
}
fn unrepresentable(rule: &'static str, field: &'static str) -> StreamFailure {
    StreamFailure {
        failure: Failure::Unrepresentable,
        rule,
        field: Some(field),
    }
}
impl StreamFailure {
    fn at_field(mut self, field: &'static str) -> Self {
        self.field = Some(field);
        self
    }
}
type Result<T> = std::result::Result<T, StreamFailure>;
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Message,
    Reasoning,
    Decision,
    WebSearch,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Commentary,
    FinalAnswer,
}
struct Carrier {
    text: Option<String>,
    messages: usize,
    unphased: bool,
}
impl Carrier {
    fn new() -> Self {
        Self {
            text: None,
            messages: 0,
            unphased: false,
        }
    }
    fn consider(&mut self, phase: Option<Phase>, text: &str) -> Result<()> {
        self.messages += 1;
        if phase == Some(Phase::Commentary) {
            return Ok(());
        }
        if text.len() > MAX_CARRIER_TEXT_BYTES {
            return Err(StreamFailure::from(Failure::Limit).at_field("carrier_text_bytes"));
        }
        if self.text.is_some() {
            return Err(protocol("ambiguous_response_carrier"));
        }
        self.unphased = phase.is_none();
        self.text = Some(text.into());
        Ok(())
    }
    fn finish(self) -> Result<String> {
        if self.unphased && self.messages != 1 {
            return Err(protocol("ambiguous_unphased_carrier"));
        }
        self.text.ok_or(protocol("terminal_carrier_missing"))
    }
}
/// A completed stream can carry its message phase on an item-added event.
/// The archive keeps terminal and item-done snapshots. Multiple unphased
/// messages can therefore leave the exact carrier ambiguous on a later read.
pub(crate) fn retained_decision_matches(
    items: &Value,
    expected: &[u8],
    profile: &str,
) -> Option<bool> {
    fn inspect<'a>(items: &'a Value, expected: &[u8], profile: &str) -> Result<Option<bool>> {
        if items["format"] != super::output_items::FORMAT {
            return Err(protocol("retained_format"));
        }
        let terminal = array(items, "terminal_output")?;
        let events = items["completed_item_events"]
            .as_object()
            .ok_or(protocol("retained_events"))?;
        let thin = terminal.is_empty() && profile == super::AccessMode::SiwcOAuth.profile();
        let count = if thin { events.len() } else { terminal.len() };
        if events.keys().any(|k| {
            k.parse::<usize>()
                .map_or(true, |i| i >= count || i.to_string() != *k)
        }) {
            return Err(protocol("retained_item_index"));
        }
        let mut ids = BTreeSet::new();
        let mut finals: Vec<&'a str> = Vec::new();
        let mut unphased: Vec<&'a str> = Vec::new();
        for index in 0..count {
            let done = events.get(&index.to_string());
            let item = terminal
                .get(index)
                .or(done)
                .ok_or(protocol("retained_item_missing"))?;
            let id = wire_id(item, "id")?;
            if !ids.insert(id) || done.is_some_and(|d| d["id"] != id || d["type"] != item["type"]) {
                return Err(protocol("retained_item_identity_mismatch"));
            }
            match item_kind(item)? {
                Kind::Message => {
                    let text = message_text(item)?;
                    let phase = message_phase(item)?;
                    let earlier = done.map(message_phase).transpose()?.flatten();
                    if done
                        .map(message_text)
                        .transpose()?
                        .is_some_and(|d| d != text)
                        || (earlier.is_some() && phase.is_some() && earlier != phase)
                    {
                        return Err(protocol("retained_message_mismatch"));
                    }
                    match phase.or(earlier) {
                        Some(Phase::FinalAnswer) => finals.push(text),
                        Some(Phase::Commentary) => {}
                        None => unphased.push(text),
                    }
                }
                Kind::Decision => {
                    let text = decision_text(item, "completed")?;
                    if let Some(other) = done {
                        if decision_text(other, "completed")? != text
                            || decision_call_id(other)? != decision_call_id(item)?
                        {
                            return Err(protocol("retained_decision_mismatch"));
                        }
                    }
                    finals.push(text);
                }
                Kind::Reasoning | Kind::WebSearch => {}
            }
        }
        Ok(match finals.as_slice() {
            [answer] => Some(answer.as_bytes() == expected),
            [] => match unphased.as_slice() {
                [answer] => Some(answer.as_bytes() == expected),
                possible if possible.iter().any(|s| s.as_bytes() == expected) => None,
                _ => Some(false),
            },
            _ => Some(false),
        })
    }
    inspect(items, expected, profile).unwrap_or(Some(false))
}

struct Item {
    id: String,
    phase: Option<Phase>,
    kind: Kind,
    added: bool,
    done: bool,
    added_status: Option<StreamStatusObservation>,
    done_status: Option<StreamStatusObservation>,
    incomplete: bool,
    part_added: bool,
    part_done: bool,
    text_done: bool,
    saw_delta: bool,
    deltas: String,
    final_text: Option<String>,
    added_complete_text: Option<String>,
    completed_snapshot: Option<Value>,
    call_id: Option<String>,
    annotations: Annotations,
}

/// Citation metadata is independent of text deltas. Providers may emit it
/// after text.done; reconcile its indices against complete content snapshots
/// without interpreting it as text, a native operation or permission.
#[derive(Default)]
struct Annotations {
    observed: BTreeMap<usize, Value>,
    complete: Option<Vec<Value>>,
}
impl Annotations {
    fn added(&mut self, index: usize, value: &Value) -> Result<()> {
        // The documented event allows null: it supplies no citation to adopt.
        if value.is_null() { return Ok(()); }
        annotation(value)?;
        if self.observed.get(&index).is_some_and(|prior| prior != value)
            || self.complete.as_ref().is_some_and(|all| all.get(index) != Some(value))
        {
            return Err(protocol("annotation_snapshot_mismatch"));
        }
        self.observed.insert(index, value.clone());
        Ok(())
    }
    fn snapshot(&mut self, part: &Value, complete: bool) -> Result<()> {
        let values = annotations(part)?;
        if complete {
            if self.observed.iter().any(|(index, value)| values.get(*index) != Some(value))
                || self.complete.as_deref().is_some_and(|prior| prior != values)
            {
                return Err(protocol("annotation_snapshot_mismatch"));
            }
            self.complete = Some(values.to_vec());
        }
        for (index, value) in values.iter().enumerate() { self.added(index, value)?; }
        Ok(())
    }
    fn message_snapshot(&mut self, message: &Value, complete: bool) -> Result<()> {
        if let Some(part) = array(message, "content")?.first() {
            self.snapshot(part, complete)?;
        }
        Ok(())
    }
}
impl Item {
    fn observe_call(&mut self, value: &Value) -> Result<()> {
        let call_id = decision_call_id(value)?;
        if self.call_id.as_deref().is_some_and(|old| old != call_id) {
            return Err(protocol("decision_call_id_changed"));
        }
        self.call_id = Some(call_id.into());
        Ok(())
    }
    fn observe_phase(&mut self, value: &Value) -> Result<()> {
        if let Some(phase) = message_phase(value)? {
            if self.phase.is_some_and(|old| old != phase) {
                return Err(protocol("message_phase_changed"));
            }
            self.phase = Some(phase);
        }
        Ok(())
    }
    fn push_delta(&mut self, delta: &str) -> Result<()> {
        if self
            .deltas
            .len()
            .checked_add(delta.len())
            .is_none_or(|len| len > MAX_CARRIER_TEXT_BYTES)
        {
            return Err(StreamFailure::from(Failure::Limit).at_field("carrier_text_bytes"));
        }
        self.deltas.push_str(delta);
        self.saw_delta = true;
        Ok(())
    }
    fn text(&mut self, text: &str) -> Result<()> {
        if text.len() > MAX_CARRIER_TEXT_BYTES {
            return Err(StreamFailure::from(Failure::Limit).at_field("carrier_text_bytes"));
        }
        if (self.saw_delta && self.deltas != text)
            || self.added_complete_text.as_deref().is_some_and(|old| old != text)
            || self.final_text.as_deref().is_some_and(|old| old != text)
        {
            return Err(protocol("carrier_text_mismatch"));
        }
        self.final_text = Some(text.into());
        Ok(())
    }
}

struct ReplyCarrier {
    projection: super::reply_progress::Projection,
    candidates: BTreeSet<usize>,
    changed_item: Option<usize>,
}

pub(super) struct Collector {
    model: String,
    public_reply: Option<ReplyCarrier>,
    decision_carrier: bool,
    web_search: bool,
    reported_search_requests: Option<u64>,
    terminal_search_items: Option<Vec<Value>>,
    allow_thin_completed: bool,
    thin_lifecycle: bool,
    line: Vec<u8>,
    data: Vec<u8>,
    event_name: Option<String>,
    saw_data: bool,
    frame_bytes: usize,
    response_id: Option<String>,
    // Separate from protocol binding: a created snapshot can identify remote
    // work even when its model, effort or other semantic fields are rejected.
    observed_response_id: Option<String>,
    progress_seen: bool,
    last_sequence: Option<u64>,
    items: BTreeMap<usize, Item>,
    response: Option<String>,
    failure: Option<StreamFailure>,
    stage: &'static str,
    event_index: Option<u64>,
    event_type: Option<&'static str>,
    last_observed_event: Option<&'static str>,
    event_type_sha256: Option<String>,
    last_item_status: Option<StreamStatusObservation>,
    remote_error_type: Option<&'static str>,
    remote_error_code: Option<&'static str>,
    remote_error_type_sha256: Option<String>,
    remote_error_code_sha256: Option<String>,
    // Host-only until credential redaction in the transport receipt.
    remote_error_event: Option<Vec<u8>>,
    incomplete_reason: Option<&'static str>,
    incomplete_reason_sha256: Option<String>,
    pub diagnostic: Option<StreamDiagnostic>,
    pub observed: usize,
    pub events: usize,
    pub completed: bool,
    saw_done_sentinel: bool,
    pub reported_terminal_status: Option<ReportedTerminalStatus>,
    pub reported_effort: Option<String>,
    pub previous_reported_effort: Option<String>,
    pub usage: Usage,
    pub retained_output_items: Option<super::RetainedOutputItems>,
}
impl Collector {
    pub fn progress_receipt(&self) -> Value {
        let items: Vec<_> = self.items.iter().map(|(index, item)| {
            let kind = match item.kind {
                Kind::Message => "message",
                Kind::Reasoning => "reasoning",
                Kind::Decision => "decision",
                Kind::WebSearch => "web_search",
            };
            let mut progress = serde_json::json!({"index":index,"kind":kind,
                "done":item.done,"incomplete":item.incomplete});
            if let Some(status) = &item.added_status {
                progress["added_status"] = serde_json::json!(status);
            }
            if let Some(status) = &item.done_status {
                progress["done_status"] = serde_json::json!(status);
            }
            if matches!(item.kind, Kind::Message | Kind::Decision) {
                progress["delta_bytes"] = serde_json::json!(item.deltas.len());
                progress["final_text_bytes"] = serde_json::json!(item.final_text.as_ref().map(String::len));
                progress["text_done"] = serde_json::json!(item.text_done);
            }
            progress
        }).collect();
        // Only fixed labels, value types/fingerprints, local flags and byte
        // counts cross this boundary. No output text, IDs or reasoning content.
        serde_json::json!({"profile":"provider-stream-progress-v1","wire":"responses",
            "last_observed_event":self.last_observed_event,"response_completed":self.completed,"items":items,
            "buffered_line_bytes":self.line.len(),"buffered_data_bytes":self.data.len()})
    }

    pub fn new(model: &str) -> Self {
        Self {
            model: model.into(),
            public_reply: None,
            decision_carrier: false,
            web_search: false,
            reported_search_requests: None,
            terminal_search_items: None,
            allow_thin_completed: false,
            thin_lifecycle: true,
            line: Vec::new(),
            data: Vec::new(),
            event_name: None,
            saw_data: false,
            frame_bytes: 0,
            response_id: None,
            observed_response_id: None,
            progress_seen: false,
            last_sequence: None,
            items: BTreeMap::new(),
            response: None,
            failure: None,
            stage: "sse_frame",
            event_index: Some(1),
            event_type: None,
            last_observed_event: None,
            event_type_sha256: None,
            last_item_status: None,
            remote_error_type: None,
            remote_error_code: None,
            remote_error_type_sha256: None,
            remote_error_code_sha256: None,
            remote_error_event: None,
            incomplete_reason: None,
            incomplete_reason_sha256: None,
            diagnostic: None,
            observed: 0,
            events: 0,
            completed: false,
            saw_done_sentinel: false,
            reported_terminal_status: None,
            reported_effort: None,
            previous_reported_effort: None,
            usage: Usage::default(),
            retained_output_items: None,
        }
    }
    pub fn with_mode(mut self, mode: super::AccessMode) -> Self {
        self.allow_thin_completed = mode == super::AccessMode::SiwcOAuth;
        self
    }
    pub fn with_decision_carrier(mut self, enabled: bool) -> Self {
        self.decision_carrier = enabled;
        self
    }
    pub fn with_public_reply(
        mut self,
        cancellation: &super::Cancellation,
        invocation: &str,
        effort: &str,
    ) -> Self {
        self.public_reply = cancellation.reply.as_ref()
            .and_then(|reply| reply.bind(invocation, effort))
            .map(|projection| ReplyCarrier {
                projection,
                candidates: BTreeSet::new(),
                changed_item: None,
            });
        self
    }

    pub fn with_web_search(mut self, enabled: bool) -> Self {
        self.web_search = enabled;
        self
    }
    pub fn web_search_receipt(&self) -> Option<Value> {
        if !self.web_search { return None; }
        let mut completed: BTreeMap<_, _> = self.items.values()
            .filter_map(|item| item.completed_snapshot.as_ref())
            .filter(|item| item["type"] == "web_search_call")
            .map(|item| (item["id"].as_str().unwrap_or_default(), item)).collect();
        for item in self.terminal_search_items.iter().flatten() {
            let id = item["id"].as_str().unwrap_or_default();
            // Either complete snapshot can omit optional action metadata.
            // Preserve the observed action without inventing absent details.
            if completed.get(id).is_some_and(|prior| prior["status"] == item["status"]
                && super::web_search::action(prior).is_some()
                && super::web_search::action(item).is_none())
            { continue; }
            completed.insert(id, item);
        }
        let started = self.items.values().filter(|item| item.kind == Kind::WebSearch).count()
            .max(completed.len());
        Some(super::web_search::receipt(completed.into_values(), started, self.completed,
            self.reported_search_requests))
    }
    pub fn push(&mut self, bytes: &[u8]) -> std::result::Result<(), Failure> {
        if let Some(failure) = self.failure {
            return Err(failure.failure);
        }
        let result = self.push_inner(bytes);
        result.map_err(|failure| self.retain_failure(failure))
    }
    fn retain_failure(&mut self, failure: StreamFailure) -> Failure {
        self.public_reply = None;
        self.failure = Some(failure);
        self.response = None;
        self.diagnostic = Some(StreamDiagnostic {
            stage: self.stage,
            event_index: self.event_index,
            event_type: self.event_type,
            event_type_sha256: self.event_type_sha256.clone(),
            remote_error_type: self.remote_error_type,
            remote_error_code: self.remote_error_code,
            remote_error_type_sha256: self.remote_error_type_sha256.clone(),
            remote_error_code_sha256: self.remote_error_code_sha256.clone(),
            incomplete_reason: self.incomplete_reason,
            incomplete_reason_sha256: self.incomplete_reason_sha256.clone(),
            item_status: self.last_item_status.clone(),
            rule: failure.rule,
            field: failure.field,
        });
        failure.failure
    }
    fn event_label(&mut self, name: &str) {
        self.event_type = Some(safe_event_type(name));
        self.last_observed_event = self.event_type;
        self.event_type_sha256 =
            (self.event_type == Some("unrecognized")).then(|| super::digest(name.as_bytes()));
    }
    pub fn error_event(&self) -> Option<&[u8]> {
        self.remote_error_event.as_deref()
    }
    // Called only immediately before a sticky remote failure.
    fn observe_remote_error(&mut self, error_type: Option<&Value>, code: Option<&Value>) {
        self.remote_error_type = safe_remote_error_label(
            error_type,
            &[
                "server_error",
                "invalid_request_error",
                "rate_limit_error",
                "insufficient_quota",
                "service_unavailable_error",
                "overloaded_error",
                "api_error",
            ],
        );
        self.remote_error_code = safe_remote_error_label(
            code,
            &[
                "server_error",
                "rate_limit_exceeded",
                "insufficient_quota",
                "context_length_exceeded",
                "invalid_encrypted_content",
                "invalid_value",
                "model_not_found",
                "slow_down",
                "server_is_overloaded",
            ],
        );
        self.remote_error_type_sha256 = unknown_error_digest(error_type, self.remote_error_type);
        self.remote_error_code_sha256 = unknown_error_digest(code, self.remote_error_code);
    }
    fn receipt_response_id(&self) -> Option<&str> {
        // A later rejected created snapshot cannot replace an established ID.
        self.response_id
            .as_deref()
            .or(self.observed_response_id.as_deref())
    }
    pub fn retained_response_id(&self) -> Option<RetainedResponseId> {
        self.receipt_response_id()
            .and_then(RetainedResponseId::from_wire)
    }
    pub fn response_id_sha256(&self) -> Option<String> {
        self.receipt_response_id()
            .map(|id| super::digest(id.as_bytes()))
    }
    fn push_inner(&mut self, bytes: &[u8]) -> Result<()> {
        self.observed = self
            .observed
            .checked_add(bytes.len())
            .ok_or_else(|| {
                unrepresentable("stream_byte_count_unrepresentable", "stream_bytes")
            })?;
        if self.observed > MAX_STREAM_BYTES {
            return Err(StreamFailure::from(Failure::Limit).at_field("stream_bytes"));
        }
        for &byte in bytes {
            self.frame_bytes += 1;
            if self.frame_bytes > MAX_FRAME_BYTES {
                return Err(StreamFailure::from(Failure::Limit).at_field("frame_bytes"));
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
                    self.event(&data)?;
                    self.observe_public_reply();
                } else if self.event_name.is_some() {
                    return Err(protocol("frame_event_without_data"));
                }
                self.data.clear();
                self.event_name = None;
                self.saw_data = false;
                self.frame_bytes = 0;
                self.stage = "sse_frame";
                self.event_index = Some(self.events as u64 + 1);
                self.event_type = None;
                self.event_type_sha256 = None;
                self.last_item_status = None;
                continue;
            }
            let line = std::str::from_utf8(&line).map_err(|_| protocol("frame_invalid_utf8"))?;
            if line.starts_with(':') {
                continue;
            }
            let (name, value) = line.split_once(':').unwrap_or((line, ""));
            let value = value.strip_prefix(' ').unwrap_or(value);
            match name {
                "data" => {
                    if self.saw_data {
                        self.data.push(b'\n');
                    }
                    self.data.extend_from_slice(value.as_bytes());
                    self.saw_data = true;
                }
                "event" if self.event_name.is_none() => {
                    self.event_label(value);
                    self.event_name = Some(value.into());
                }
                // SSE transport IDs and retry hints do not authorize a replay.
                "id" | "retry" => (),
                _ => return Err(protocol("frame_unsupported_field")),
            }
        }
        Ok(())
    }
    pub fn finish(&mut self) -> std::result::Result<String, Failure> {
        self.public_reply = None;
        if let Some(failure) = self.failure {
            return Err(failure.failure);
        }
        self.stage = "stream_eof";
        self.event_index = None;
        self.event_type = None;
        self.event_type_sha256 = None;
        self.last_item_status = None;
        let result = self.finish_inner();
        result.map_err(|failure| self.retain_failure(failure))
    }
    fn finish_inner(&mut self) -> Result<String> {
        if !self.line.is_empty() || self.saw_data || self.event_name.is_some() || !self.completed {
            return Err(protocol("eof_unfinished_or_uncompleted"));
        }
        self.response.take().ok_or(protocol("eof_missing_carrier"))
    }
    fn event(&mut self, bytes: &[u8]) -> Result<()> {
        self.stage = "event";
        self.last_item_status = None;
        if self.saw_done_sentinel {
            return Err(protocol("event_after_completion"));
        }
        if bytes == b"[DONE]" {
            if !self.completed || self.event_name.is_some() {
                return Err(protocol("event_json_invalid"));
            }
            self.saw_done_sentinel = true;
            return Ok(());
        }
        self.events += 1;
        self.event_index = Some(self.events as u64);
        let event = parse_json_unique(bytes).map_err(|error| {
            protocol(match error {
                JsonProfileError::InvalidJson => "event_json_invalid",
                JsonProfileError::DuplicateKey => "event_json_duplicate_key",
            })
        })?;
        let kind = string(&event, "type")?;
        self.event_label(kind);
        if kind == "response.created" && self.observed_response_id.is_none() {
            if let Some(id) = event
                .get("response")
                .and_then(|r| r.get("id"))
                .and_then(Value::as_str)
            {
                if RetainedResponseId::from_wire(id).is_some() {
                    self.observed_response_id = Some(id.into());
                }
            }
        }
        if self.completed {
            return Err(protocol("event_after_completion"));
        }
        if self.event_name.as_deref().is_some_and(|name| name != kind) {
            return Err(protocol("event_name_mismatch"));
        }
        if let Some(sequence) = event.get("sequence_number") {
            let sequence = sequence.as_u64().ok_or(protocol("sequence_invalid"))?;
            if self.last_sequence.is_some_and(|old| sequence <= old) {
                return Err(protocol("sequence_not_increasing"));
            }
            self.thin_lifecycle &= self
                .last_sequence
                .map_or(sequence == 0, |old| old.checked_add(1) == Some(sequence));
            self.last_sequence = Some(sequence);
        } else {
            self.thin_lifecycle = false;
        }
        if let Some(model) = event.get("model") {
            if model.as_str() != Some(self.model.as_str()) {
                return Err(Failure::ReportedModelMismatch.into());
            }
        }
        if kind == "keepalive" {
            // The live OAuth route can emit heartbeats while reasoning. They
            // carry no output or completion authority and do not reset time or
            // byte/event bounds. Refuse an unexpected semantic payload.
            if event.as_object().is_none_or(|fields| {
                fields
                    .keys()
                    .any(|key| !matches!(key.as_str(), "type" | "sequence_number" | "response_id"))
            }) {
                return Err(protocol("keepalive_fields_invalid"));
            }
            if let Some(id) = event.get("response_id") {
                if id.as_str().is_none() || id.as_str() != self.response_id.as_deref() {
                    return Err(protocol("keepalive_response_id_mismatch"));
                }
            }
            return Ok(());
        }
        if matches!(
            kind,
            "response.created"
                | "response.in_progress"
                | "response.completed"
                | "response.failed"
                | "response.incomplete"
        ) {
            self.observe_effort(
                event
                    .get("response")
                    .ok_or(protocol("lifecycle_response_missing"))?,
            )?;
        }
        if kind == "response.created" {
            if self.response_id.is_some() {
                return Err(protocol("duplicate_created"));
            }
            let response = event
                .get("response")
                .ok_or(protocol("created_response_missing"))?;
            check_response(response, &self.model, "in_progress")?;
            if !array(response, "output")?.is_empty() {
                return Err(protocol("created_output_not_empty"));
            }
            self.response_id = Some(wire_id(response, "id")?.into());
            if let Some(id) = event.get("response_id") {
                if id.as_str() != self.response_id.as_deref() {
                    return Err(protocol("created_response_id_mismatch"));
                }
            }
            return Ok(());
        }
        if matches!(kind, "error" | "response.error") {
            // A provider can reject a request before creating a response.
            // Preserve its sanitized error labels without inventing response
            // identity, usage, completion or authority to adopt any output.
            if let (Some(expected), Some(id)) =
                (self.response_id.as_deref(), event.get("response_id"))
            {
                if id.as_str() != Some(expected) {
                    return Err(protocol("event_response_id_mismatch"));
                }
            }
            let error = event.get("error").filter(|value| value.is_object());
            self.remote_error_event = Some(bytes.to_vec());
            self.observe_remote_error(
                error.and_then(|value| value.get("type")),
                error.unwrap_or(&event).get("code"),
            );
            return Err(StreamFailure {
                failure: Failure::RemoteFailure,
                rule: "provider_error",
                field: None,
            });
        }
        let response_id = self
            .response_id
            .as_deref()
            .ok_or(protocol("event_before_created"))?;
        if let Some(id) = event.get("response_id") {
            if id.as_str() != Some(response_id) {
                return Err(protocol("event_response_id_mismatch"));
            }
        }
        match kind {
            "response.metadata" => {
                // The Codex Responses protocol emits auxiliary metadata between
                // lifecycle events. It supplies no output, usage, or completion
                // authority; only identity observations affect this collector.
                for observation in [&event, event.get("response").unwrap_or(&Value::Null)] {
                    if let Some(model) = observation.get("model") {
                        if model.as_str() != Some(self.model.as_str()) {
                            return Err(Failure::ReportedModelMismatch.into());
                        }
                    }
                    check_metadata_headers(observation.get("headers"), &self.model)?;
                }
                if let Some(id) = event.get("response").and_then(|r| r.get("id")) {
                    if id.as_str() != Some(response_id) {
                        return Err(protocol("metadata_response_id_mismatch"));
                    }
                }
            }
            "response.queued" => {
                let response = event
                    .get("response")
                    .ok_or(protocol("queued_response_missing"))?;
                check_response(response, &self.model, "queued")?;
                if wire_id(response, "id")? != response_id {
                    return Err(protocol("queued_response_id_mismatch"));
                }
                if !array(response, "output")?.is_empty() {
                    return Err(protocol("queued_output_not_empty"));
                }
            }
            "response.in_progress" => {
                if self.progress_seen {
                    return Err(protocol("duplicate_in_progress"));
                }
                let response = event
                    .get("response")
                    .ok_or(protocol("progress_response_missing"))?;
                check_response(response, &self.model, "in_progress")?;
                if wire_id(response, "id")? != response_id {
                    return Err(protocol("progress_response_id_mismatch"));
                }
                // Match response.created: snapshots may not introduce output.
                if !array(response, "output")?.is_empty() {
                    return Err(protocol("progress_output_not_empty"));
                }
                self.progress_seen = true;
            }
            "response.completed" => {
                let response = event
                    .get("response")
                    .ok_or(protocol("completed_response_missing"))?;
                check_response(response, &self.model, "completed")?;
                if wire_id(response, "id")? != response_id {
                    return Err(protocol("completed_response_id_mismatch"));
                }
                self.reported_terminal_status = Some(ReportedTerminalStatus::Completed);
                self.usage = usage(response.get("usage"))?;
                self.reported_search_requests = response["tool_usage"]["web_search"]["num_requests"].as_u64();
                if self.items.values().any(|item| item.incomplete) {
                    return Err(protocol("completed_after_incomplete_item"));
                }
                let output = array(response, "output")?;
                if output.is_empty() && self.allow_thin_completed {
                    self.response = Some(self.thin_completion_text()?);
                    self.retain_output_items(response, output);
                    self.completed = true;
                    return Ok(());
                }
                let mut ids = BTreeSet::new();
                let mut carrier = Carrier::new();
                for (index, item) in output.iter().enumerate() {
                    let id = wire_id(item, "id")?;
                    if !ids.insert(id) {
                        return Err(protocol("duplicate_terminal_item_id"));
                    }
                    let kind = item_kind(item)?;
                    if kind == Kind::Decision && !self.decision_carrier {
                        return Err(protocol("unexpected_decision_carrier"));
                    }
                    if kind == Kind::WebSearch && !self.web_search {
                        return Err(protocol("unexpected_web_search"));
                    }
                    if let Some(tracked) = self.items.get(&index) {
                        if tracked.id != id || tracked.kind != kind {
                            return Err(protocol("terminal_item_identity_mismatch"));
                        }
                    }
                    match kind {
                        Kind::Message => {
                            let text = message_text(item)?;
                            let mut phase = message_phase(item)?;
                            if let Some(tracked) = self.items.get_mut(&index) {
                                tracked.observe_phase(item)?;
                                phase = tracked.phase;
                                tracked.text(text)?;
                                tracked.annotations.message_snapshot(item, true)?;
                            }
                            if self.decision_carrier && phase != Some(Phase::Commentary) {
                                return Err(protocol("decision_carrier_required"));
                            }
                            carrier.consider(phase, text)?;
                        }
                        Kind::Reasoning => reasoning_item(item, true, false)?,
                        Kind::WebSearch => {
                            if let Some(field) = super::web_search::invalid_item_field(item, true) {
                                return Err(protocol("web_search_terminal_shape").at_field(field));
                            }
                            if let Some(done) = self.items.get(&index).and_then(|i| i.completed_snapshot.as_ref()) {
                                let actions_conflict = super::web_search::action(done)
                                    .zip(super::web_search::action(item))
                                    .is_some_and(|(before, after)| before != after);
                                if done["status"] != item["status"] || actions_conflict {
                                    return Err(protocol("web_search_terminal_conflict"));
                                }
                            }
                        }
                        Kind::Decision => {
                            let text = decision_text(item, "completed")?;
                            if let Some(tracked) = self.items.get_mut(&index) {
                                tracked.observe_call(item)?;
                                tracked.text(text)?;
                            }
                            carrier.consider(Some(Phase::FinalAnswer), text)?;
                        }
                    }
                }
                if self.items.keys().any(|index| *index >= output.len()) {
                    return Err(protocol("terminal_item_index_missing"));
                }
                self.response = Some(carrier.finish()?);
                self.terminal_search_items = Some(output.iter()
                    .filter(|item| item["type"] == "web_search_call").cloned().collect());
                self.retain_output_items(response, output);
                self.completed = true;
            }
            "response.failed" | "response.incomplete" => {
                let response = event
                    .get("response")
                    .ok_or(protocol("failed_response_missing"))?;
                if wire_id(response, "id")? != response_id {
                    return Err(protocol("failed_response_id_mismatch"));
                }
                if string(response, "model")? != self.model {
                    return Err(Failure::ReportedModelMismatch.into());
                }
                let expected = if kind == "response.failed" {
                    "failed"
                } else {
                    "incomplete"
                };
                if string(response, "status")? != expected {
                    return Err(protocol("remote_terminal_status_mismatch"));
                }
                self.reported_terminal_status = Some(if kind == "response.failed" {
                    ReportedTerminalStatus::Failed
                } else {
                    ReportedTerminalStatus::Incomplete
                });
                // A failed response can still report completed read-only
                // searches. Retain those actions without adopting its text.
                self.terminal_search_items = response["output"].as_array().map(|items|
                    items.iter().filter(|item| super::web_search::valid_item(item, true))
                        .cloned().collect());
                if kind == "response.incomplete" {
                    let reason = response.get("incomplete_details").and_then(|value| value.get("reason"));
                    self.incomplete_reason = safe_remote_error_label(reason, &["max_output_tokens", "content_filter"]);
                    self.incomplete_reason_sha256 = unknown_error_digest(reason, self.incomplete_reason);
                }
                self.usage = usage(response.get("usage"))?;
                self.reported_search_requests = response["tool_usage"]["web_search"]["num_requests"].as_u64();
                if kind == "response.failed" {
                    if let Some(error) = response.get("error") {
                        self.observe_remote_error(error.get("type"), error.get("code"));
                    }
                }
                return Err(StreamFailure {
                    failure: Failure::RemoteFailure,
                    rule: if kind == "response.failed" {
                        "provider_failed"
                    } else {
                        "provider_incomplete"
                    },
                    field: None,
                });
            }
            "response.refusal.delta" | "response.refusal.done" => {
                return Err(Failure::RemoteFailure.into());
            }
            "response.output_item.added" | "response.output_item.done" => {
                let value = event.get("item").ok_or(protocol("output_item_missing"))?;
                let observed_status = status_observation(value.get("status"));
                self.last_item_status = Some(observed_status.clone());
                let kind_of_item = item_kind(value)?;
                if kind_of_item == Kind::Decision && !self.decision_carrier {
                    return Err(protocol("unexpected_decision_carrier"));
                }
                if kind_of_item == Kind::WebSearch && !self.web_search {
                    return Err(protocol("unexpected_web_search"));
                }
                let index = index(&event, "output_index")?;
                let id = wire_id(value, "id")?;
                let item = self.track(index, id, kind_of_item)?;
                if kind_of_item == Kind::Message {
                    item.observe_phase(value)?;
                } else if kind_of_item == Kind::Decision {
                    item.observe_call(value)?;
                }
                if kind == "response.output_item.added" {
                    item.added_status = Some(observed_status);
                    if item.added
                        || item.done
                        || item.saw_delta
                        || item.part_added
                        || item.text_done
                    {
                        return Err(protocol("item_added_out_of_order"));
                    }
                    if kind_of_item == Kind::Message {
                        if string(value, "role")? != "assistant" {
                            return Err(protocol("message_added_shape").at_field("role"));
                        }
                        let status = string(value, "status")?;
                        if !matches!(status, "in_progress" | "completed") {
                            return Err(protocol("message_added_shape").at_field("status"));
                        }
                        let text = message_content(value)?.filter(|text| !text.is_empty());
                        if status == "in_progress" && text.is_some() {
                            return Err(protocol("message_added_shape").at_field("content"));
                        }
                        // Added headers are provisional even when the provider
                        // serializes a completed status. Never mark the item done
                        // or supply final text from this event. A populated
                        // snapshot must agree with subsequent complete text;
                        // empty headers carry no text to adopt or compare.
                        if status == "completed" {
                            if let Some(t) = text {
                                if t.len() > MAX_CARRIER_TEXT_BYTES {
                                    return Err(StreamFailure::from(Failure::Limit).at_field("carrier_text_bytes"));
                                }
                                item.added_complete_text = Some(t.to_owned());
                            }
                        }
                        item.annotations.message_snapshot(value, false)?;
                    } else if kind_of_item == Kind::Decision {
                        if !decision_text(value, "in_progress")?.is_empty() {
                            return Err(protocol("decision_added_input_not_empty"));
                        }
                    } else if kind_of_item == Kind::WebSearch {
                        if let Some(field) = super::web_search::invalid_item_field(value, false) {
                            return Err(protocol("web_search_added_shape").at_field(field));
                        }
                        if !matches!(value["status"].as_str(), Some("in_progress" | "searching")) {
                            return Err(protocol("web_search_added_shape").at_field("status"));
                        }
                    } else {
                        reasoning_item(value, false, false)?;
                    }
                    item.added = true;
                } else {
                    item.done_status = Some(observed_status);
                    if item.done {
                        return Err(protocol("duplicate_item_done"));
                    }
                    // An incomplete item is not the terminal response event.
                    // Continue to observe the provider's final status and usage;
                    // no partial item can become an adoptable carrier.
                    // A partial message/decision cannot become a complete
                    // answer. An incomplete read-only search can still be
                    // followed by a complete answer explaining its limitation.
                    item.incomplete = kind_of_item != Kind::WebSearch
                        && value.get("status").and_then(Value::as_str) == Some("incomplete");
                    if kind_of_item == Kind::Message && item.incomplete {
                        if let Some(text) = message_content(value)? {
                            item.text(text)?;
                        }
                        item.annotations.message_snapshot(value, false)?;
                    } else if kind_of_item == Kind::Message {
                        item.text(message_text(value)?)?;
                        item.annotations.message_snapshot(value, true)?;
                    } else if kind_of_item == Kind::Decision {
                        item.text(decision_text(value, if item.incomplete { "incomplete" } else { "completed" })?)?;
                    } else if kind_of_item == Kind::WebSearch {
                        if let Some(field) = super::web_search::invalid_item_field(value, true) {
                            return Err(protocol("web_search_done_shape").at_field(field));
                        }
                    } else {
                        reasoning_item(value, true, true)?;
                    }
                    item.done = true;
                    item.completed_snapshot = Some(value.clone());
                }
            }
            "response.content_part.added"
            | "response.content_part.done"
            | "response.output_text.delta"
            | "response.output_text.done"
            | "response.output_text.annotation.added" => {
                // OpenRouter and other Responses providers emit content_part.added/done
                // for reasoning items (part.type = "reasoning_text" or "summary_text").
                if matches!(kind, "response.content_part.added" | "response.content_part.done")
                    && matches!(
                        event
                            .get("part")
                            .and_then(|p| p.get("type"))
                            .and_then(Value::as_str),
                        Some("reasoning_text" | "summary_text")
                    )
                {
                    let _ = index(&event, "content_index")?;
                    self.thin_lifecycle = false;
                    let item = self.track(
                        index(&event, "output_index")?,
                        wire_id(&event, "item_id")?,
                        Kind::Reasoning,
                    )?;
                    if item.done {
                        return Err(protocol("reasoning_after_item_done"));
                    }
                    return Ok(());
                }
                if index(&event, "content_index")? != 0 {
                    return Err(protocol("message_content_index"));
                }
                let item = self.track(
                    index(&event, "output_index")?,
                    wire_id(&event, "item_id")?,
                    Kind::Message,
                )?;
                if item.done {
                    return Err(protocol("content_after_item_done"));
                }
                match kind {
                    "response.output_text.annotation.added" => {
                        let annotation = event.get("annotation")
                            .ok_or(protocol("annotation_missing"))?;
                        item.annotations.added(index(&event, "annotation_index")?, annotation)?;
                    }
                    "response.output_text.delta" => {
                        if item.text_done || item.part_done {
                            return Err(protocol("delta_after_text_done"));
                        }
                        let delta = string(&event, "delta")?;
                        item.push_delta(delta)?;
                    }
                    "response.output_text.done" => {
                        if item.text_done || item.part_done {
                            return Err(protocol("duplicate_text_done"));
                        }
                        item.text(string(&event, "text")?)?;
                        item.text_done = true;
                    }
                    "response.content_part.added" => {
                        if item.part_added || item.part_done || item.saw_delta || item.text_done {
                            return Err(protocol("part_added_out_of_order"));
                        }
                        if !output_text(event.get("part").ok_or(protocol("content_part_missing"))?)?
                            .is_empty()
                        {
                            return Err(protocol("added_text_not_empty"));
                        }
                        item.annotations.snapshot(&event["part"], false)?;
                        item.part_added = true;
                    }
                    _ => {
                        if item.part_done {
                            return Err(protocol("duplicate_part_done"));
                        }
                        item.text(output_text(
                            event.get("part").ok_or(protocol("content_part_missing"))?,
                        )?)?;
                        item.annotations.snapshot(&event["part"], true)?;
                        item.part_done = true;
                    }
                }
            }
            "response.custom_tool_call_input.delta" | "response.custom_tool_call_input.done" => {
                if !self.decision_carrier { return Err(protocol("unexpected_decision_carrier")); }
                let item = self.track(index(&event, "output_index")?, wire_id(&event, "item_id")?, Kind::Decision)?;
                if item.done || item.text_done { return Err(protocol("decision_input_after_done")); }
                if kind == "response.custom_tool_call_input.delta" {
                    item.push_delta(string(&event, "delta")?)?;
                } else {
                    item.text(string(&event, "input")?)?;
                    item.text_done = true;
                }
            }
            "response.web_search_call.in_progress"
            | "response.web_search_call.searching"
            | "response.web_search_call.completed" => {
                if !self.web_search { return Err(protocol("unexpected_web_search")); }
                let item = self.track(index(&event, "output_index")?,
                    wire_id(&event, "item_id")?, Kind::WebSearch)?;
                if item.done { return Err(protocol("web_search_after_item_done")); }
            }
            "response.reasoning_summary_part.added"
            | "response.reasoning_summary_part.done"
            | "response.reasoning_summary_text.delta"
            | "response.reasoning_summary_text.done"
            | "response.reasoning_text.delta"
            | "response.reasoning_text.done" => {
                // Detailed reasoning subevents are not reconciled here. They
                // still require a full terminal snapshot, never thin recovery.
                self.thin_lifecycle = false;
                let item = self.track(
                    index(&event, "output_index")?,
                    wire_id(&event, "item_id")?,
                    Kind::Reasoning,
                )?;
                if item.done {
                    return Err(protocol("reasoning_after_item_done"));
                }
                // Reasoning is observed by the stream parser and never retained
                // as carrier text, receipt content, or executable instructions.
            }
            _ => return Err(protocol("unsupported_event_type")),
        }
        Ok(())
    }
    fn observe_public_reply(&mut self) {
        let Some(carrier) = self.public_reply.as_mut() else { return };
        let effort_ok = self.reported_effort.as_deref().is_none_or(|effort| {
            effort == carrier.projection.expected_effort
                || (carrier.projection.expected_effort == "default" && !self.decision_carrier)
        });
        if !effort_ok {
            self.public_reply = None;
            return;
        }
        if let Some(selected) = &self.response {
            carrier.projection.terminal(selected);
            return;
        }
        let Some(changed) = carrier.changed_item.take() else { return };
        let item = &self.items[&changed];
        if item.incomplete {
            self.public_reply = None;
            return;
        }
        // An unphased message or anonymous delta still competes for the output,
        // but cannot expose text. Revisit only the item touched by this event.
        if item.kind == Kind::Decision || item.kind == Kind::Message && item.phase != Some(Phase::Commentary) {
            carrier.candidates.insert(changed);
        } else {
            carrier.candidates.remove(&changed);
        }
        if carrier.candidates.len() != 1 {
            carrier.projection.unbind_item();
            return;
        }
        let index = *carrier.candidates.first().unwrap();
        let item = &self.items[&index];
        let bound = match item.kind {
            Kind::Message => !self.decision_carrier && item.phase == Some(Phase::FinalAnswer),
            Kind::Decision => self.decision_carrier && item.call_id.is_some(),
            Kind::Reasoning | Kind::WebSearch => false,
        };
        if !bound || !(item.added || item.done) {
            carrier.projection.unbind_item();
            return;
        }
        carrier.projection.observe_item(
            index,
            item.final_text.as_deref().unwrap_or(&item.deltas),
            item.final_text.is_some(),
        );
    }

    fn thin_completion_text(&self) -> Result<String> {
        if !self.thin_lifecycle {
            return Err(protocol("thin_lifecycle_not_complete"));
        }
        let mut carrier = Carrier::new();
        for (expected, (index, item)) in self.items.iter().enumerate() {
            if *index != expected || !item.added || !item.done {
                return Err(protocol("thin_item_lifecycle_missing"));
            }
            if item.kind == Kind::Message {
                if !item.part_added || !item.text_done || !item.part_done {
                    return Err(protocol("thin_message_lifecycle_missing"));
                }
                // Each item's final text was checked against that item's deltas
                // and done snapshots. Never promote deltas or an item.done alone.
                if self.decision_carrier && item.phase != Some(Phase::Commentary) {
                    return Err(protocol("decision_carrier_required"));
                }
                carrier.consider(
                    item.phase,
                    item.final_text
                        .as_deref()
                        .ok_or(protocol("thin_carrier_missing"))?,
                )?;
            } else if item.kind == Kind::Decision {
                if !self.decision_carrier || !item.text_done || item.call_id.is_none() {
                    return Err(protocol("thin_decision_lifecycle_missing"));
                }
                carrier.consider(Some(Phase::FinalAnswer), item.final_text.as_deref()
                    .ok_or(protocol("thin_carrier_missing"))?)?;
            }
        }
        carrier.finish()
    }
    fn retain_output_items(&mut self, response: &Value, output: &[Value]) {
        let events = self.items.iter().filter_map(|(index, item)| {
            item.completed_snapshot.as_ref().map(|value| (*index, value.clone()))
        }).collect();
        self.retained_output_items = Some(super::RetainedOutputItems::capture(
            response, output, events,
        ));
    }

    fn observe_effort(&mut self, response: &Value) -> Result<()> {
        let Some(reasoning) = response.get("reasoning").filter(|value| !value.is_null()) else {
            return Ok(());
        };
        let reasoning = reasoning
            .as_object()
            .ok_or(protocol("reasoning_metadata_invalid"))?;
        let Some(effort) = reasoning.get("effort").filter(|value| !value.is_null()) else {
            return Ok(());
        };
        let effort = effort.as_str().ok_or(protocol("effort_invalid"))?;
        let effort = super::reported_effort_label(effort).ok_or(StreamFailure {
            failure: Failure::ReportedEffortMismatch,
            rule: "unrecognized_reported_effort",
            field: Some("effort"),
        })?;
        if self
            .reported_effort
            .as_deref()
            .is_some_and(|old| old != effort)
        {
            // Preserve both exact observations before the sticky rejection.
            self.previous_reported_effort = self.reported_effort.replace(effort.into());
            return Err(Failure::ReportedEffortMismatch.into());
        }
        self.reported_effort = Some(effort.into());
        Ok(())
    }
    fn track(&mut self, index: usize, id: &str, kind: Kind) -> Result<&mut Item> {
        if let Some(carrier) = &mut self.public_reply {
            carrier.changed_item = Some(index);
        }
        if self
            .items
            .iter()
            .any(|(other_index, item)| *other_index != index && item.id == id)
        {
            return Err(protocol("duplicate_item_id"));
        }
        if !self.items.contains_key(&index) && index != self.items.len() {
            self.thin_lifecycle = false;
        }
        let item = self.items.entry(index).or_insert_with(|| Item {
            id: id.into(),
            phase: None,
            kind,
            added: false,
            done: false,
            added_status: None,
            done_status: None,
            incomplete: false,
            part_added: false,
            part_done: false,
            text_done: false,
            saw_delta: false,
            deltas: String::new(),
            final_text: None,
            added_complete_text: None,
            completed_snapshot: None,
            call_id: None,
            annotations: Annotations::default(),
        });
        if item.id != id || item.kind != kind {
            return Err(protocol("item_identity_changed"));
        }
        Ok(item)
    }
}
fn status_observation(value: Option<&Value>) -> StreamStatusObservation {
    let value_type = match value {
        None => "missing",
        Some(Value::Null) => "null",
        Some(Value::Bool(_)) => "boolean",
        Some(Value::Number(_)) => "number",
        Some(Value::String(_)) => "string",
        Some(Value::Array(_)) => "array",
        Some(Value::Object(_)) => "object",
    };
    let recognized_value = match value.and_then(Value::as_str) {
        Some("in_progress") => Some("in_progress"),
        Some("completed") => Some("completed"),
        Some("incomplete") => Some("incomplete"),
        Some("failed") => Some("failed"),
        Some("queued") => Some("queued"),
        Some("cancelled") => Some("cancelled"),
        Some("searching") => Some("searching"),
        _ => None,
    };
    let value_sha256 = value.and_then(Value::as_str)
        .filter(|_| recognized_value.is_none()).map(|label| super::digest(label.as_bytes()));
    StreamStatusObservation { value_type, recognized_value, value_sha256 }
}
fn check_metadata_headers(headers: Option<&Value>, model: &str) -> Result<()> {
    let Some(headers) = headers.filter(|v| !v.is_null()) else {
        return Ok(());
    };
    let headers = headers
        .as_object()
        .ok_or(protocol("metadata_headers_invalid").at_field("headers"))?;
    for (name, value) in headers {
        if name.eq_ignore_ascii_case("openai-model") || name.eq_ignore_ascii_case("x-openai-model")
        {
            // Public Codex supports string or array-valued headers. Check every
            // value rather than let a matching first value hide a conflict.
            fn matches_model(value: &Value, model: &str) -> bool {
                match value {
                    Value::String(value) => value == model,
                    Value::Array(values) => {
                        !values.is_empty() && values.iter().all(|v| matches_model(v, model))
                    }
                    _ => false,
                }
            }
            if !matches_model(value, model) {
                return Err(Failure::ReportedModelMismatch.into());
            }
        }
    }
    Ok(())
}
fn string<'a>(value: &'a Value, key: &'static str) -> Result<&'a str> {
    value
        .get(key)
        .and_then(Value::as_str)
        .ok_or(protocol("field_string").at_field(key))
}
fn wire_id<'a>(value: &'a Value, key: &'static str) -> Result<&'a str> {
    let id = string(value, key)?;
    if id.is_empty() || id.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err(protocol("wire_id_invalid").at_field(key));
    }
    Ok(id)
}
fn array<'a>(value: &'a Value, key: &'static str) -> Result<&'a Vec<Value>> {
    value
        .get(key)
        .and_then(Value::as_array)
        .ok_or(protocol("field_array").at_field(key))
}
fn index(value: &Value, key: &'static str) -> Result<usize> {
    usize::try_from(
        value
            .get(key)
            .and_then(Value::as_u64)
            .ok_or(protocol("field_unsigned_index").at_field(key))?,
    )
    .map_err(|_| protocol("index_out_of_range").at_field(key))
}
fn check_response(value: &Value, model: &str, status: &str) -> Result<()> {
    if string(value, "model")? != model {
        return Err(Failure::ReportedModelMismatch.into());
    }
    if string(value, "status")? != status
        || value.get("error").is_some_and(|v| !v.is_null())
        || value
            .get("incomplete_details")
            .is_some_and(|v| !v.is_null())
    {
        return Err(protocol("response_status_or_error_conflict"));
    }
    Ok(())
}
fn item_kind(value: &Value) -> Result<Kind> {
    match string(value, "type")? {
        "message" => Ok(Kind::Message),
        "reasoning" => Ok(Kind::Reasoning),
        "custom_tool_call" => Ok(Kind::Decision),
        "web_search_call" => Ok(Kind::WebSearch),
        _ => Err(Failure::RemoteFailure.into()),
    }
}
fn decision_call_id(value: &Value) -> Result<&str> {
    if string(value, "name")? != super::decision_grammar::TOOL {
        return Err(protocol("unexpected_custom_tool"));
    }
    wire_id(value, "call_id")
}
fn decision_text<'a>(value: &'a Value, status: &str) -> Result<&'a str> {
    decision_call_id(value)?;
    if string(value, "status")? != status { return Err(protocol("decision_status_mismatch")); }
    string(value, "input")
}
fn output_text(value: &Value) -> Result<&str> {
    if string(value, "type")? != "output_text" || value.get("refusal").is_some_and(|v| !v.is_null())
    {
        return Err(Failure::RemoteFailure.into());
    }
    annotations(value)?;
    string(value, "text")
}
fn annotations(value: &Value) -> Result<&[Value]> {
    let Some(values) = value.get("annotations") else { return Ok(&[]); };
    let values = values.as_array().ok_or(protocol("annotations_not_array"))?;
    for value in values { annotation(value)?; }
    Ok(values)
}
fn annotation(value: &Value) -> Result<()> {
    let range = || -> Result<()> {
        // These are provider text offsets, not UTF-8 native-file ranges. Do not
        // reinterpret them against decoded Decision strings or truncate them.
        if index(value, "start_index")? > index(value, "end_index")? {
            return Err(protocol("annotation_range_reversed"));
        }
        Ok(())
    };
    match string(value, "type")? {
        "url_citation" => {
            range()?;
            string(value, "title")?;
            url::Url::parse(string(value, "url")?)
                .map_err(|_| protocol("annotation_url_invalid"))?;
        }
        "file_citation" => {
            wire_id(value, "file_id")?;
            string(value, "filename")?;
            index(value, "index")?;
        }
        "container_file_citation" => {
            range()?;
            wire_id(value, "container_id")?;
            wire_id(value, "file_id")?;
            string(value, "filename")?;
        }
        "file_path" => {
            wire_id(value, "file_id")?;
            index(value, "index")?;
        }
        _ => return Err(protocol("annotation_type_unsupported")),
    }
    Ok(())
}
fn message_phase(value: &Value) -> Result<Option<Phase>> {
    match value.get("phase").filter(|v| !v.is_null()) {
        None => Ok(None),
        Some(Value::String(phase)) if phase == "commentary" => Ok(Some(Phase::Commentary)),
        Some(Value::String(phase)) if phase == "final_answer" => Ok(Some(Phase::FinalAnswer)),
        _ => Err(protocol("message_phase_invalid")),
    }
}
fn message_text(value: &Value) -> Result<&str> {
    if value.get("status").and_then(Value::as_str) == Some("incomplete") {
        return Err(StreamFailure {
            failure: Failure::RemoteFailure,
            rule: "message_incomplete",
            field: None,
        });
    }
    if string(value, "status")? != "completed" {
        return Err(protocol("message_role_or_status"));
    }
    message_content(value)?.ok_or(protocol("message_content_count"))
}
fn message_content(value: &Value) -> Result<Option<&str>> {
    if string(value, "role")? != "assistant" {
        return Err(protocol("message_role_or_status"));
    }
    let content = array(value, "content")?;
    if content.len() > 1 {
        return Err(protocol("message_content_count"));
    }
    content.first().map(output_text).transpose()
}
fn reasoning_item(value: &Value, terminal: bool, allow_incomplete: bool) -> Result<()> {
    if let Some(status) = value.get("status") {
        let incomplete = terminal && status.as_str() == Some("incomplete");
        if incomplete && !allow_incomplete {
            return Err(StreamFailure {
                failure: Failure::RemoteFailure,
                rule: "reasoning_incomplete",
                field: None,
            });
        }
        let expected = if terminal { "completed" } else { "in_progress" };
        if !incomplete && status.as_str() != Some(expected) {
            return Err(protocol("reasoning_status"));
        }
    }
    if let Some(summary) = value.get("summary") {
        for part in summary
            .as_array()
            .ok_or(protocol("reasoning_summary_shape"))?
        {
            if string(part, "type")? != "summary_text" {
                return Err(Failure::RemoteFailure.into());
            }
            string(part, "text")?;
        }
    }
    Ok(())
}
fn usage(value: Option<&Value>) -> Result<Usage> {
    let Some(value) = value.filter(|v| !v.is_null()) else {
        return Ok(Usage::default());
    };
    if !value.is_object() {
        return Err(protocol("usage_not_object"));
    }
    fn counter(value: Option<&Value>) -> Result<Option<u64>> {
        value
            .filter(|v| !v.is_null())
            .map(|v| v.as_u64().ok_or(protocol("usage_counter_invalid")))
            .transpose()
    }
    let details = value.get("input_tokens_details").filter(|v| !v.is_null());
    if details.is_some_and(|v| !v.is_object()) {
        return Err(protocol("usage_details_invalid"));
    }
    let writes = details
        .and_then(|v| v.get("cache_write_tokens_details"))
        .filter(|v| !v.is_null());
    if writes.is_some_and(|v| !v.is_object()) {
        return Err(protocol("usage_cache_write_details_invalid"));
    }
    let output_details = value.get("output_tokens_details").filter(|v| !v.is_null());
    if output_details.is_some_and(|v| !v.is_object()) {
        return Err(protocol("usage_output_details_invalid"));
    }
    let actual_cost_microusd = value
        .get("cost")
        .and_then(Value::as_f64)
        .filter(|c| c.is_finite() && *c >= 0.0)
        .map(|c| (c * 1_000_000.0).round() as u64);
    let result = Usage {
        input_tokens: counter(value.get("input_tokens"))?,
        cached_input_tokens: counter(details.and_then(|v| v.get("cached_tokens")))?,
        cache_write_input_tokens: counter(details.and_then(|v| v.get("cache_write_tokens")))?,
        cache_write_30m_input_tokens: counter(writes.and_then(|v| v.get("ttl_30m_tokens")))?,
        cache_write_12h_input_tokens: counter(writes.and_then(|v| v.get("ttl_12h_tokens")))?,
        output_tokens: counter(value.get("output_tokens"))?,
        reasoning_tokens: counter(output_details.and_then(|v| v.get("reasoning_tokens")))?,
        total_tokens: counter(value.get("total_tokens"))?,
        actual_cost_microusd,
    };
    if let (Some(cached), Some(input)) = (result.cached_input_tokens, result.input_tokens) {
        if cached > input {
            return Err(protocol("cached_tokens_exceed_input"));
        }
    }
    if let (Some(input), Some(output), Some(total)) = (
        result.input_tokens,
        result.output_tokens,
        result.total_tokens,
    ) {
        if input.checked_add(output) != Some(total) {
            return Err(protocol("usage_total_mismatch"));
        }
    }
    Ok(result)
}

fn unknown_error_digest(value: Option<&Value>, label: Option<&str>) -> Option<String> {
    if label != Some("unrecognized") {
        return None;
    }
    value?.as_str().map(|value| super::digest(value.as_bytes()))
}

fn safe_remote_error_label(
    value: Option<&Value>,
    allowlist: &[&'static str],
) -> Option<&'static str> {
    match value {
        None | Some(Value::Null) => None,
        Some(Value::String(value)) => Some(
            allowlist
                .iter()
                .copied()
                .find(|label| *label == value.as_str())
                .unwrap_or("unrecognized"),
        ),
        Some(_) => Some("non_string"),
    }
}

fn safe_event_type(name: &str) -> &'static str {
    match name {
        "keepalive" => "keepalive",
        "response.created" => "response.created",
        "response.in_progress" => "response.in_progress",
        "response.metadata" => "response.metadata",
        "response.completed" => "response.completed",
        "response.failed" => "response.failed",
        "response.incomplete" => "response.incomplete",
        "error" => "error",
        "response.error" => "response.error",
        "response.refusal.delta" => "response.refusal.delta",
        "response.refusal.done" => "response.refusal.done",
        "response.output_item.added" => "response.output_item.added",
        "response.output_item.done" => "response.output_item.done",
        "response.content_part.added" => "response.content_part.added",
        "response.content_part.done" => "response.content_part.done",
        "response.output_text.delta" => "response.output_text.delta",
        "response.output_text.done" => "response.output_text.done",
        "response.custom_tool_call_input.delta" => "response.custom_tool_call_input.delta",
        "response.custom_tool_call_input.done" => "response.custom_tool_call_input.done",
        "response.reasoning_summary_part.added" => "response.reasoning_summary_part.added",
        "response.reasoning_summary_part.done" => "response.reasoning_summary_part.done",
        "response.reasoning_summary_text.delta" => "response.reasoning_summary_text.delta",
        "response.reasoning_summary_text.done" => "response.reasoning_summary_text.done",
        "response.reasoning_text.delta" => "response.reasoning_text.delta",
        "response.reasoning_text.done" => "response.reasoning_text.done",
        "response.output_text.annotation.added" => "response.output_text.annotation.added",
        "response.queued" => "response.queued",
        "response.web_search_call.in_progress" => "response.web_search_call.in_progress",
        "response.web_search_call.searching" => "response.web_search_call.searching",
        "response.web_search_call.completed" => "response.web_search_call.completed",
        _ => "unrecognized",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_openrouter_reasoning_content_parts_and_done_sentinel() {
        let model = "nvidia/nemotron-3.5-super-vl:free";
        let mut collector = Collector::new(model).with_mode(super::super::AccessMode::OpenRouterApiKey);
        let stream = concat!(
            "data: {\"type\":\"response.created\",\"response\":{\"id\":\"gen-1796537801-abc\",\"object\":\"response\",\"model\":\"nvidia/nemotron-3.5-super-vl:free\",\"status\":\"in_progress\",\"output\":[],\"error\":null,\"incomplete_details\":null,\"reasoning\":null,\"usage\":null},\"sequence_number\":0}\n\n",
            "data: {\"type\":\"response.in_progress\",\"response\":{\"id\":\"gen-1796537801-abc\",\"object\":\"response\",\"model\":\"nvidia/nemotron-3.5-super-vl:free\",\"status\":\"in_progress\",\"output\":[],\"error\":null,\"incomplete_details\":null,\"reasoning\":null,\"usage\":null},\"sequence_number\":1}\n\n",
            "data: {\"type\":\"response.output_item.added\",\"output_index\":0,\"item\":{\"id\":\"rs_tmp_1\",\"type\":\"reasoning\",\"status\":\"in_progress\",\"summary\":[]},\"sequence_number\":2}\n\n",
            "data: {\"type\":\"response.content_part.added\",\"output_index\":0,\"item_id\":\"rs_tmp_1\",\"content_index\":0,\"part\":{\"type\":\"reasoning_text\",\"text\":\"\"},\"sequence_number\":3}\n\n",
            "data: {\"type\":\"response.reasoning_text.delta\",\"output_index\":0,\"item_id\":\"rs_tmp_1\",\"content_index\":0,\"delta\":\"think\",\"sequence_number\":4}\n\n",
            "data: {\"type\":\"response.reasoning_text.done\",\"output_index\":0,\"item_id\":\"rs_tmp_1\",\"content_index\":0,\"text\":\"think\",\"sequence_number\":5}\n\n",
            "data: {\"type\":\"response.content_part.done\",\"output_index\":0,\"item_id\":\"rs_tmp_1\",\"content_index\":0,\"part\":{\"type\":\"reasoning_text\",\"text\":\"think\"},\"sequence_number\":6}\n\n",
            "data: {\"type\":\"response.output_item.done\",\"output_index\":0,\"item\":{\"id\":\"rs_tmp_1\",\"type\":\"reasoning\",\"status\":\"completed\",\"content\":[{\"type\":\"reasoning_text\",\"text\":\"think\"}],\"summary\":[]},\"sequence_number\":7}\n\n",
            "data: {\"type\":\"response.output_item.added\",\"output_index\":1,\"item\":{\"id\":\"msg_tmp_1\",\"type\":\"message\",\"status\":\"in_progress\",\"role\":\"assistant\",\"content\":[]},\"sequence_number\":8}\n\n",
            "data: {\"type\":\"response.content_part.added\",\"output_index\":1,\"item_id\":\"msg_tmp_1\",\"content_index\":0,\"part\":{\"type\":\"output_text\",\"text\":\"\",\"annotations\":[]},\"sequence_number\":9}\n\n",
            "data: {\"type\":\"response.output_text.delta\",\"output_index\":1,\"item_id\":\"msg_tmp_1\",\"content_index\":0,\"delta\":\"{\\\"ok\\\":true}\",\"sequence_number\":10}\n\n",
            "data: {\"type\":\"response.output_text.done\",\"output_index\":1,\"item_id\":\"msg_tmp_1\",\"content_index\":0,\"text\":\"{\\\"ok\\\":true}\",\"sequence_number\":11}\n\n",
            "data: {\"type\":\"response.content_part.done\",\"output_index\":1,\"item_id\":\"msg_tmp_1\",\"content_index\":0,\"part\":{\"type\":\"output_text\",\"text\":\"{\\\"ok\\\":true}\",\"annotations\":[]},\"sequence_number\":12}\n\n",
            "data: {\"type\":\"response.output_item.done\",\"output_index\":1,\"item\":{\"id\":\"msg_tmp_1\",\"type\":\"message\",\"status\":\"completed\",\"role\":\"assistant\",\"content\":[{\"type\":\"output_text\",\"text\":\"{\\\"ok\\\":true}\",\"annotations\":[]}]},\"sequence_number\":13}\n\n",
            "data: {\"type\":\"response.completed\",\"response\":{\"id\":\"gen-1796537801-abc\",\"object\":\"response\",\"model\":\"nvidia/nemotron-3.5-super-vl:free\",\"status\":\"completed\",\"output\":[{\"id\":\"rs_tmp_1\",\"type\":\"reasoning\",\"status\":\"completed\",\"content\":[{\"type\":\"reasoning_text\",\"text\":\"think\"}],\"summary\":[]},{\"id\":\"msg_tmp_1\",\"type\":\"message\",\"status\":\"completed\",\"role\":\"assistant\",\"content\":[{\"type\":\"output_text\",\"text\":\"{\\\"ok\\\":true}\",\"annotations\":[]}]}],\"error\":null,\"incomplete_details\":null,\"usage\":{\"input_tokens\":54,\"output_tokens\":90,\"total_tokens\":144,\"cost\":0.0}},\"sequence_number\":14}\n\n",
            "data: [DONE]\n\n"
        );
        collector.push(stream.as_bytes()).expect("OpenRouter stream should parse cleanly");
        let body = collector.finish().expect("OpenRouter stream should finish cleanly");
        assert_eq!(body, "{\"ok\":true}");
        assert!(collector.retained_response_id().is_some());
        assert_eq!(collector.usage.total_tokens, Some(144));
        assert_eq!(collector.usage.actual_cost_microusd, Some(0));
    }

    #[test]
    fn rejects_done_sentinel_before_completion() {
        let mut collector = Collector::new("nvidia/nemotron-3.5-super-vl:free");
        let err = collector.push(b"data: [DONE]\n\n").unwrap_err();
        assert_eq!(err, Failure::Protocol);
    }
}
