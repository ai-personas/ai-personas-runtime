#![allow(dead_code)]

//! Live Inter-Persona & Command Execution Flow Module.
//!
//! Provides a 100%-data-grounded, WAL-safe, zero-polling projection of:
//! - Accepted persona turn decisions (`invocations WHERE state='accepted'`)
//! - Completed and live running commands (`versions(kind='command_run')` + live `outbox`)
//!   with deterministic `Command Output ↻ Next Turn` linking via `participation` cursors
//! - All four deduplicated inter-persona & self relay channels (direct messages &
//!   coordination, command self-loops, cross-persona file handoffs, and deliveries/reviews)
//! - Bounded UI-thread LRU caching and lazy on-demand full stream/response/exchange loading.

pub mod ledger;

pub use ledger::FlowWorker;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

const DETAIL_CACHE_MAX_BYTES: usize = 16 * 1024 * 1024;
const DETAIL_CACHE_MAX_ENTRIES: usize = 128;

/// Normalized destination of a flow relay.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum RelayTarget {
    Peer(String),
    SelfLoop { turn: u64, streak: u32 },
    User,
    Team(String),
    Operator(String),
    Runtime,
}

impl RelayTarget {
    /// Human-readable destination label using caller-supplied persona display names.
    pub fn display_label(&self, name_fn: impl Fn(&str) -> String) -> String {
        match self {
            Self::Peer(id) => name_fn(id),
            Self::SelfLoop { turn, streak } => match (*turn > 0, *streak > 1) {
                (true, true) => format!("Self \u{21bb} T{turn} (\u{00d7}{streak})"),
                (true, false) => format!("Self \u{21bb} T{turn}"),
                (false, true) => format!("Self \u{21bb} (\u{00d7}{streak})"),
                (false, false) => "Self \u{21bb}".to_owned(),
            },
            Self::User => "User".to_owned(),
            Self::Team(scope) => {
                let trimmed = scope.trim();
                if trimmed.is_empty() || trimmed == "*" || trimmed.starts_with("work-") {
                    "Team".to_owned()
                } else {
                    format!("Team ({trimmed})")
                }
            }
            Self::Operator(name) => {
                let trimmed = name.strip_prefix("operator:").unwrap_or(name).trim();
                if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("user") {
                    "Operator".to_owned()
                } else {
                    trimmed.to_owned()
                }
            }
            Self::Runtime => "Runtime".to_owned(),
        }
    }

    /// Returns the target persona ID when this relay is addressed directly to a peer persona.
    pub fn peer_id(&self) -> Option<&str> {
        match self {
            Self::Peer(id) => Some(id.as_str()),
            _ => None,
        }
    }
}

/// Primary classification for each deduplicated relay entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum FlowRelayKind {
    Command,
    Message,
    Handoff,
    FileHandoff,
    Delivery,
    Review,
}

impl FlowRelayKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Command => "Command",
            Self::Message => "Message",
            Self::Handoff => "Handoff",
            Self::FileHandoff => "File Handoff",
            Self::Delivery => "Delivery",
            Self::Review => "Review",
        }
    }
}

/// Deterministic link from a command's output to the next accepted turn of the same persona
/// whose participation cursor consumed the command's `tool_result` event.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NextTurnReaction {
    pub invocation_id: String,
    pub turn_no: u64,
    pub accepted_at: i64,
    pub work_status: String,
    pub work_reason: String,
    pub continuation_kind: String,
    pub continuation_detail: String,
    pub next_tools: Vec<String>,
}

/// Grounded summary of a completed `command_run` receipt or a live `outbox` command.
#[derive(Clone, Debug)]
pub struct CommandRunSummary {
    pub id: u64,
    pub seq: Option<i64>,
    pub created: i64,
    pub work_id: String,
    pub actor: String,
    pub invocation_id: Option<String>,
    pub receipt_handle: String,
    pub receipt_digest: String,
    pub tool: String,
    pub program: String,
    pub command_line: String,
    pub directory_mode: String,
    pub working_directory: String,
    pub exit_code: Option<i64>,
    pub signal: Option<i64>,
    pub timed_out: bool,
    pub cancelled: bool,
    pub success: bool,
    pub problem: bool,
    pub is_live: bool,
    pub live_state: String,
    pub elapsed_ms: Option<u64>,
    pub error: Option<String>,
    pub stdout_preview: String,
    pub stderr_preview: String,
    pub stdout_bytes: u64,
    pub stderr_bytes: u64,
    pub stdout_complete: bool,
    pub stderr_complete: bool,
    pub stdout_object: Option<String>,
    pub stderr_object: Option<String>,
    pub outputs: Vec<String>,
    pub missing_outputs: Vec<String>,
    pub receiving_delivery: Option<String>,
    pub next_turn: Option<NextTurnReaction>,
}

impl CommandRunSummary {
    pub fn detail_key(&self) -> FlowDetailKey {
        FlowDetailKey::CommandStreams {
            receipt_digest: self.receipt_digest.clone(),
            stdout_object: self.stdout_object.clone(),
            stderr_object: self.stderr_object.clone(),
        }
    }
}

/// Grounded summary of an accepted `DecisionV4` turn (`invocations WHERE state='accepted'`).
#[derive(Clone, Debug)]
pub struct TurnResponseSummary {
    pub id: u64,
    pub invocation_id: String,
    pub work_id: String,
    pub actor: String,
    pub created: i64,
    pub updated: i64,
    pub response_digest: String,
    pub headline: String,
    pub reply: Option<String>,
    pub work_status: String,
    pub work_reason: String,
    pub continuation_kind: String,
    pub continuation_detail: String,
    pub stance_effect: Option<String>,
    pub working_note: Option<String>,
    pub op_tools: Vec<String>,
    pub outbound_peers: Vec<(String, String)>,
}

impl TurnResponseSummary {
    pub fn detail_key(&self) -> FlowDetailKey {
        FlowDetailKey::TurnResponse {
            response_digest: self.response_digest.clone(),
        }
    }
}

/// One deduplicated chronological relay across messages, commands, file handoffs,
/// deliveries, and reviews.
#[derive(Clone, Debug)]
pub struct FlowRelay {
    pub id: u64,
    pub seq: Option<i64>,
    pub created: i64,
    pub work_id: String,
    pub invocation_id: Option<String>,
    pub from_actor: String,
    pub from_is_operator: bool,
    pub to: RelayTarget,
    pub kind: FlowRelayKind,
    pub is_self_loop: bool,
    pub kind_badge: String,
    pub headline: String,
    pub body_preview: String,
    pub full_body: Option<String>,
    pub event_digest: Option<String>,
    pub reply_to: Option<String>,
    pub command: Option<Arc<CommandRunSummary>>,
    pub response: Option<Arc<TurnResponseSummary>>,
    pub file_paths: Vec<String>,
    pub references: Vec<String>,
    pub verdict: Option<String>,
    pub problem: bool,
}

impl FlowRelay {
    pub fn detail_key(&self) -> Option<FlowDetailKey> {
        if let Some(cmd) = &self.command {
            if !cmd.receipt_digest.is_empty()
                || cmd.stdout_object.is_some()
                || cmd.stderr_object.is_some()
            {
                return Some(cmd.detail_key());
            }
        }
        if let Some(digest) = &self.event_digest {
            if !digest.is_empty() {
                return Some(FlowDetailKey::PeerExchange {
                    event_digest: digest.clone(),
                });
            }
        }
        if let Some(resp) = &self.response {
            if !resp.response_digest.is_empty() {
                return Some(resp.detail_key());
            }
        }
        None
    }
}

/// Most recent non-self-loop passing event (globally or within a single work).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HottestHandoff {
    pub relay_id: u64,
    pub seq: Option<i64>,
    pub created: i64,
    pub work_id: String,
    pub from: String,
    pub to: String,
    pub kind_badge: String,
    pub headline: String,
    pub snippet: String,
    pub file_path: Option<String>,
}

/// Per-persona flow summary. `recent_responses` and `recent_commands` are ordered newest-first
/// (index 0 matches `last_response` / `last_command`).
#[derive(Clone, Debug, Default)]
pub struct PersonaFlowSummary {
    pub actor: String,
    pub last_response: Option<Arc<TurnResponseSummary>>,
    pub recent_responses: Vec<Arc<TurnResponseSummary>>,
    pub last_command: Option<Arc<CommandRunSummary>>,
    pub recent_commands: Vec<Arc<CommandRunSummary>>,
    pub live_command: Option<Arc<CommandRunSummary>>,
    pub last_passed_to: Option<RelayTarget>,
    pub last_passed_relay_id: Option<u64>,
    pub last_passed_seq: Option<i64>,
    pub last_passed_created: Option<i64>,
    pub last_passed_snippet: Option<String>,
    pub self_iteration_streak: u32,
    pub sent_by_peer: BTreeMap<String, u32>,
    pub recv_by_peer: BTreeMap<String, u32>,
}

/// Immutable snapshot of the inter-persona & command execution flow ledger.
///
/// `relays` is ordered chronologically (oldest to newest, with live `outbox` commands
/// at the newest end), matching `FileRevisionLedger::revisions`.
#[derive(Clone, Debug, Default)]
pub struct FlowLedger {
    pub generation: u64,
    pub max_version_rowid: i64,
    pub max_event_seq: i64,
    pub max_accepted_updated: i64,
    pub has_older: bool,
    pub relays: Arc<Vec<FlowRelay>>,
    pub by_persona: BTreeMap<String, PersonaFlowSummary>,
    pub relay_indices_by_persona: BTreeMap<String, Vec<usize>>,
    pub relay_indices_by_work: BTreeMap<String, Vec<usize>>,
    pub hottest_handoff: Option<HottestHandoff>,
    pub hottest_handoff_by_work: BTreeMap<String, HottestHandoff>,
    pub total_commands: usize,
    pub total_passing: usize,
    pub total_responses: usize,
    pub(crate) relay_index_by_id: Arc<HashMap<u64, usize>>,
    pub(crate) relay_index_by_seq: Arc<HashMap<i64, usize>>,
}

impl FlowLedger {
    pub fn persona(&self, id: &str) -> Option<&PersonaFlowSummary> {
        self.by_persona.get(id)
    }

    pub fn relay_by_id(&self, id: u64) -> Option<&FlowRelay> {
        let &idx = self.relay_index_by_id.get(&id)?;
        self.relays.get(idx)
    }

    pub fn relay_by_seq(&self, seq: i64) -> Option<&FlowRelay> {
        let &idx = self.relay_index_by_seq.get(&seq)?;
        self.relays.get(idx)
    }

    pub fn hottest_for_work(&self, work: Option<&str>) -> Option<&HottestHandoff> {
        match work {
            Some(work_id) => self.hottest_handoff_by_work.get(work_id),
            None => self.hottest_handoff.as_ref(),
        }
    }

    pub fn persona_relay_indices(&self, id: &str) -> &[usize] {
        self.relay_indices_by_persona
            .get(id)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    pub fn work_relay_indices(&self, work: &str) -> &[usize] {
        self.relay_indices_by_work
            .get(work)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }
}

/// Content-addressed key for lazy on-demand expansion in the UI.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum FlowDetailKey {
    CommandStreams {
        receipt_digest: String,
        stdout_object: Option<String>,
        stderr_object: Option<String>,
    },
    TurnResponse {
        response_digest: String,
    },
    PeerExchange {
        event_digest: String,
    },
}

/// Expanded full detail loaded off-thread with strict byte caps.
#[derive(Clone, Debug)]
pub enum FlowDetail {
    CommandStreams {
        full_command_line: String,
        stdout_text: String,
        stdout_total_bytes: u64,
        stdout_truncated: bool,
        stderr_text: String,
        stderr_total_bytes: u64,
        stderr_truncated: bool,
        heap_bytes: usize,
    },
    TurnResponse {
        headline: String,
        work_reason: String,
        continuation_detail: String,
        stance_effect: Option<String>,
        working_note: Option<String>,
        operations: Vec<(String, String, String)>,
        heap_bytes: usize,
    },
    PeerExchange {
        full_text: String,
        references: Vec<String>,
        reply_to: Option<String>,
        heap_bytes: usize,
    },
}

impl FlowDetail {
    pub fn heap_bytes(&self) -> usize {
        match self {
            Self::CommandStreams { heap_bytes, .. }
            | Self::TurnResponse { heap_bytes, .. }
            | Self::PeerExchange { heap_bytes, .. } => *heap_bytes,
        }
    }
}

struct DetailLruNode {
    key: FlowDetailKey,
    value: Arc<FlowDetail>,
    bytes: usize,
    prev: Option<usize>,
    next: Option<usize>,
}

/// Self-contained UI-thread byte- and entry-bounded LRU cache (16 MiB / 128 entries)
/// for lazy `FlowDetail` expansions.
pub struct FlowDetailCache {
    index: HashMap<FlowDetailKey, usize>,
    nodes: Vec<Option<DetailLruNode>>,
    free: Vec<usize>,
    head: Option<usize>,
    tail: Option<usize>,
    total_bytes: usize,
    max_bytes: usize,
    max_entries: usize,
    in_flight: HashSet<FlowDetailKey>,
}

impl Default for FlowDetailCache {
    fn default() -> Self {
        Self::new()
    }
}

impl FlowDetailCache {
    pub fn new() -> Self {
        Self {
            index: HashMap::new(),
            nodes: Vec::new(),
            free: Vec::new(),
            head: None,
            tail: None,
            total_bytes: 0,
            max_bytes: DETAIL_CACHE_MAX_BYTES,
            max_entries: DETAIL_CACHE_MAX_ENTRIES,
            in_flight: HashSet::new(),
        }
    }

    /// Non-mutating read-only lookup for UI paint passes (does not enqueue a fetch).
    pub fn peek(&self, key: &FlowDetailKey) -> Option<&Arc<FlowDetail>> {
        let &idx = self.index.get(key)?;
        self.nodes[idx].as_ref().map(|node| &node.value)
    }

    /// Returns cached detail if present (updating LRU recency); otherwise enqueues a
    /// single background fetch on `worker` and returns `None`.
    pub fn get_or_request(
        &mut self,
        key: FlowDetailKey,
        worker: &FlowWorker,
    ) -> Option<Arc<FlowDetail>> {
        if let Some(&idx) = self.index.get(&key) {
            self.move_to_front(idx);
            return self.nodes[idx].as_ref().map(|node| Arc::clone(&node.value));
        }
        if self.in_flight.insert(key.clone()) {
            worker.request_detail(key);
        }
        None
    }

    /// Inserts a completed detail result from `FlowWorker::poll()` and enforces LRU bounds.
    pub fn insert(&mut self, key: FlowDetailKey, detail: Arc<FlowDetail>) {
        self.in_flight.remove(&key);
        let bytes = detail.heap_bytes().max(64);
        if let Some(&idx) = self.index.get(&key) {
            if let Some(node) = self.nodes[idx].as_mut() {
                self.total_bytes = self
                    .total_bytes
                    .saturating_sub(node.bytes)
                    .saturating_add(bytes);
                node.value = detail;
                node.bytes = bytes;
            }
            self.move_to_front(idx);
            self.evict_if_needed();
            return;
        }

        let node = DetailLruNode {
            key: key.clone(),
            value: detail,
            bytes,
            prev: None,
            next: None,
        };
        let idx = if let Some(slot) = self.free.pop() {
            self.nodes[slot] = Some(node);
            slot
        } else {
            let slot = self.nodes.len();
            self.nodes.push(Some(node));
            slot
        };

        self.push_front(idx);
        self.index.insert(key, idx);
        self.total_bytes = self.total_bytes.saturating_add(bytes);
        self.evict_if_needed();
    }

    pub fn is_loading(&self, key: &FlowDetailKey) -> bool {
        self.in_flight.contains(key)
    }

    pub fn clear(&mut self) {
        self.index.clear();
        self.nodes.clear();
        self.free.clear();
        self.head = None;
        self.tail = None;
        self.total_bytes = 0;
        self.in_flight.clear();
    }

    fn move_to_front(&mut self, idx: usize) {
        if self.head == Some(idx) {
            return;
        }
        self.unlink(idx);
        self.push_front(idx);
    }

    fn unlink(&mut self, idx: usize) {
        let (prev, next) = match self.nodes[idx].as_mut() {
            Some(node) => (node.prev.take(), node.next.take()),
            None => return,
        };

        if let Some(p) = prev {
            if let Some(pnode) = self.nodes[p].as_mut() {
                pnode.next = next;
            }
        } else {
            self.head = next;
        }

        if let Some(n) = next {
            if let Some(nnode) = self.nodes[n].as_mut() {
                nnode.prev = prev;
            }
        } else {
            self.tail = prev;
        }
    }

    fn push_front(&mut self, idx: usize) {
        let old_head = self.head;
        if let Some(node) = self.nodes[idx].as_mut() {
            node.prev = None;
            node.next = old_head;
        }
        if let Some(h) = old_head {
            if let Some(hnode) = self.nodes[h].as_mut() {
                hnode.prev = Some(idx);
            }
        } else {
            self.tail = Some(idx);
        }
        self.head = Some(idx);
    }

    fn pop_back(&mut self) -> bool {
        let Some(idx) = self.tail else {
            return false;
        };
        self.unlink(idx);
        if let Some(node) = self.nodes[idx].take() {
            self.index.remove(&node.key);
            self.total_bytes = self.total_bytes.saturating_sub(node.bytes);
            self.free.push(idx);
            true
        } else {
            false
        }
    }

    fn evict_if_needed(&mut self) {
        while self.index.len() > 1
            && (self.index.len() > self.max_entries || self.total_bytes > self.max_bytes)
        {
            if !self.pop_back() {
                break;
            }
        }
    }
}
