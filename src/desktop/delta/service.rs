//! Persistent background worker pool and bounded CPU/GPU LRU caches for visual deltas.
//!
//! Two dedicated worker threads own persistent read-only SQLite connections
//! (`SQLITE_OPEN_READ_ONLY | SQLITE_OPEN_NO_MUTEX`, `PRAGMA query_only = ON`,
//! `PRAGMA temp_store = MEMORY`, `PRAGMA cache_size = -16384`,
//! `PRAGMA mmap_size = 2147418112`)
//! and never hold locks across UI frames. All CPU result caching and budgeted
//! GPU texture uploads live strictly on the UI thread.

use super::engines::compute_delta_checked;
use super::{DeltaKey, DeltaResult, DeltaVisual};
use eframe::egui::{self, Color32, ColorImage, TextureHandle, TextureOptions};
use rusqlite::{Connection, InterruptHandle, OpenFlags};
use std::borrow::Borrow;
use std::cmp::Ordering as CmpOrdering;
use std::collections::{BinaryHeap, HashMap, HashSet};
use std::hash::Hash;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

const WORKER_COUNT: usize = 2;
const CPU_CACHE_MAX_BYTES: usize = 64 * 1024 * 1024;
const CPU_CACHE_MAX_ENTRIES: usize = 512;
const GPU_POOL_MAX_BYTES: usize = 48 * 1024 * 1024;
const GPU_POOL_MAX_TEXTURES: usize = 64;
const MAX_POLL_RESULTS_PER_FRAME: usize = 8;
const MAX_TEXTURE_UPLOADS_PER_FRAME: usize = 2;
const MAX_QUEUE_LEN: usize = 1024;
const TRANSIENT_ERROR_TTL: Duration = Duration::from_secs(2);
const TRANSIENT_ERROR_CAP: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Priority {
    Interactive = 0,
    Visible = 1,
    Prefetch = 2,
}

#[derive(Clone, Debug)]
struct QueuedJob {
    key: DeltaKey,
    priority: Priority,
    enqueued_epoch: u64,
    seq: u64,
}

impl PartialEq for QueuedJob {
    fn eq(&self, other: &Self) -> bool {
        self.priority == other.priority && self.seq == other.seq
    }
}

impl Eq for QueuedJob {}

impl PartialOrd for QueuedJob {
    fn partial_cmp(&self, other: &Self) -> Option<CmpOrdering> {
        Some(self.cmp(other))
    }
}

impl Ord for QueuedJob {
    fn cmp(&self, other: &Self) -> CmpOrdering {
        // Lower Priority discriminant is higher urgency (Interactive < Visible < Prefetch).
        // Within equal priority, process the most recent request first (LIFO).
        other
            .priority
            .cmp(&self.priority)
            .then_with(|| self.seq.cmp(&other.seq))
    }
}

#[derive(Clone, Copy, Debug)]
struct QueuedMeta {
    priority: Priority,
    epoch: u64,
    seq: u64,
}

#[derive(Default)]
struct QueueState {
    heap: BinaryHeap<QueuedJob>,
    in_flight: HashSet<DeltaKey>,
    queued: HashMap<DeltaKey, QueuedMeta>,
    next_seq: u64,
}

struct SharedQueue {
    state: Mutex<QueueState>,
    cvar: Condvar,
    viewport_epoch: Arc<AtomicU64>,
    shutdown: Arc<AtomicBool>,
    interrupts: Mutex<Vec<Option<InterruptHandle>>>,
}

struct WorkerOutcome {
    result: Arc<DeltaResult>,
    cacheable: bool,
}

struct LruNode<K, V> {
    key: K,
    value: V,
    bytes: usize,
    prev: Option<usize>,
    next: Option<usize>,
}

/// O(1) slab-backed intrusive doubly-linked LRU bounded by entry count and byte footprint.
pub(crate) struct ByteLru<K, V> {
    index: HashMap<K, usize>,
    nodes: Vec<Option<LruNode<K, V>>>,
    free: Vec<usize>,
    head: Option<usize>,
    tail: Option<usize>,
    total_bytes: usize,
    max_bytes: usize,
    max_entries: usize,
}

impl<K: Eq + Hash + Clone, V> ByteLru<K, V> {
    pub(crate) fn new(max_bytes: usize, max_entries: usize) -> Self {
        Self {
            index: HashMap::new(),
            nodes: Vec::new(),
            free: Vec::new(),
            head: None,
            tail: None,
            total_bytes: 0,
            max_bytes,
            max_entries: max_entries.max(1),
        }
    }

    pub(crate) fn contains_key<Q>(&self, key: &Q) -> bool
    where
        K: Borrow<Q>,
        Q: Hash + Eq + ?Sized,
    {
        self.index.contains_key(key)
    }

    pub(crate) fn peek<Q>(&self, key: &Q) -> Option<&V>
    where
        K: Borrow<Q>,
        Q: Hash + Eq + ?Sized,
    {
        let idx = *self.index.get(key)?;
        self.nodes[idx].as_ref().map(|n| &n.value)
    }

    pub(crate) fn get<Q>(&mut self, key: &Q) -> Option<&V>
    where
        K: Borrow<Q>,
        Q: Hash + Eq + ?Sized,
    {
        let idx = *self.index.get(key)?;
        self.move_to_front(idx);
        self.nodes[idx].as_ref().map(|n| &n.value)
    }

    pub(crate) fn insert(&mut self, key: K, value: V, bytes: usize) {
        if let Some(&idx) = self.index.get(&key) {
            if let Some(node) = self.nodes[idx].as_mut() {
                self.total_bytes = self
                    .total_bytes
                    .saturating_sub(node.bytes)
                    .saturating_add(bytes);
                node.value = value;
                node.bytes = bytes;
            }
            self.move_to_front(idx);
            self.evict_if_needed();
            return;
        }

        let node = LruNode {
            key: key.clone(),
            value,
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

    pub(crate) fn clear(&mut self) {
        self.index.clear();
        self.nodes.clear();
        self.free.clear();
        self.head = None;
        self.tail = None;
        self.total_bytes = 0;
    }

    pub(crate) fn len(&self) -> usize {
        self.index.len()
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.index.is_empty()
    }

    pub(crate) fn bytes(&self) -> usize {
        self.total_bytes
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
            Some(node) => {
                let p = node.prev.take();
                let n = node.next.take();
                (p, n)
            }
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

struct TexturePool {
    lru: ByteLru<String, TextureHandle>,
    uploads_this_frame: usize,
}

impl TexturePool {
    fn new() -> Self {
        Self {
            lru: ByteLru::new(GPU_POOL_MAX_BYTES, GPU_POOL_MAX_TEXTURES),
            uploads_this_frame: 0,
        }
    }

    fn begin_frame(&mut self) {
        self.uploads_this_frame = 0;
    }

    fn get_or_upload(
        &mut self,
        ctx: &egui::Context,
        cache_id: &str,
        image: &Arc<ColorImage>,
        deferred_repaint: &mut bool,
    ) -> Option<TextureHandle> {
        if let Some(handle) = self.lru.get(cache_id) {
            return Some(handle.clone());
        }
        if self.uploads_this_frame >= MAX_TEXTURE_UPLOADS_PER_FRAME {
            if !*deferred_repaint {
                *deferred_repaint = true;
                ctx.request_repaint();
            }
            return None;
        }
        self.uploads_this_frame += 1;
        let tex_bytes = image.size[0]
            .saturating_mul(image.size[1])
            .saturating_mul(4)
            .max(4);
        let handle = ctx.load_texture(
            cache_id.to_owned(),
            egui::ImageData::Color(Arc::clone(image)),
            TextureOptions::LINEAR,
        );
        self.lru.insert(cache_id.to_owned(), handle.clone(), tex_bytes);
        Some(handle)
    }
}

/// High-performance off-thread visual delta computation service with bounded
/// UI-thread CPU result LRU (64 MiB / 512 entries) and budgeted GPU texture pool
/// (48 MiB / 64 textures, max 2 uploads/frame).
pub struct DeltaService {
    ctx: egui::Context,
    shared: Arc<SharedQueue>,
    result_rx: mpsc::Receiver<WorkerOutcome>,
    cache: ByteLru<DeltaKey, Arc<DeltaResult>>,
    transient_errors: HashMap<DeltaKey, (Instant, Arc<DeltaResult>)>,
    textures: TexturePool,
    deferred_repaint_requested: bool,
    workers: Vec<JoinHandle<()>>,
}

impl DeltaService {
    pub fn new(root: PathBuf, ctx: egui::Context) -> Self {
        let shared = Arc::new(SharedQueue {
            state: Mutex::new(QueueState::default()),
            cvar: Condvar::new(),
            viewport_epoch: Arc::new(AtomicU64::new(0)),
            shutdown: Arc::new(AtomicBool::new(false)),
            interrupts: Mutex::new((0..WORKER_COUNT).map(|_| None).collect()),
        });
        let (result_tx, result_rx) = mpsc::channel::<WorkerOutcome>();

        let mut workers = Vec::with_capacity(WORKER_COUNT);
        for worker_idx in 0..WORKER_COUNT {
            let shared_ref = Arc::clone(&shared);
            let root_ref = root.clone();
            let ctx_ref = ctx.clone();
            let tx_ref = result_tx.clone();
            let spawned = thread::Builder::new()
                .name(format!("delta-worker-{worker_idx}"))
                .spawn(move || worker_loop(worker_idx, shared_ref, root_ref, ctx_ref, tx_ref));
            if let Ok(handle) = spawned {
                workers.push(handle);
            }
        }

        Self {
            ctx,
            shared,
            result_rx,
            cache: ByteLru::new(CPU_CACHE_MAX_BYTES, CPU_CACHE_MAX_ENTRIES),
            transient_errors: HashMap::new(),
            textures: TexturePool::new(),
            deferred_repaint_requested: false,
            workers,
        }
    }

    /// Resets per-frame GPU texture upload and repaint-deferral counters.
    pub fn begin_frame(&mut self) {
        self.textures.begin_frame();
        self.deferred_repaint_requested = false;
    }

    /// Drains up to 8 ready results per frame into the UI-thread CPU LRU cache.
    pub fn poll_results(&mut self) {
        let mut drained_keys: Vec<DeltaKey> = Vec::new();
        let mut drained_count = 0usize;
        let now = Instant::now();

        while drained_count < MAX_POLL_RESULTS_PER_FRAME {
            match self.result_rx.try_recv() {
                Ok(outcome) => {
                    drained_count += 1;
                    let key = outcome.result.key.clone();
                    if outcome.cacheable {
                        let heap_bytes = outcome.result.heap_bytes.max(64);
                        self.transient_errors.remove(&key);
                        self.cache.insert(key.clone(), outcome.result, heap_bytes);
                    } else {
                        // Do NOT permanently cache transient I/O / "Store unavailable" errors in LRU.
                        // Retain a tiny bounded short-TTL cooldown entry to avoid 60Hz retry spin loops.
                        self.transient_errors.retain(|_, (until, _)| *until > now);
                        if self.transient_errors.len() >= TRANSIENT_ERROR_CAP {
                            if let Some(oldest) = self
                                .transient_errors
                                .iter()
                                .min_by_key(|(_, (until, _))| *until)
                                .map(|(k, _)| k.clone())
                            {
                                self.transient_errors.remove(&oldest);
                            }
                        }
                        self.transient_errors.insert(
                            key.clone(),
                            (now + TRANSIENT_ERROR_TTL, outcome.result),
                        );
                    }
                    drained_keys.push(key);
                }
                Err(mpsc::TryRecvError::Empty | mpsc::TryRecvError::Disconnected) => break,
            }
        }

        if !drained_keys.is_empty() {
            let mut state = self
                .shared
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            for key in drained_keys {
                state.in_flight.remove(&key);
            }
        }

        // If we saturated the per-frame drain cap, request one more frame to drain the remainder.
        if drained_count >= MAX_POLL_RESULTS_PER_FRAME && !self.deferred_repaint_requested {
            self.deferred_repaint_requested = true;
            self.ctx.request_repaint();
        }
    }

    /// O(1) UI-thread cache lookup with zero lock contention. Bumps LRU recency on hit.
    pub fn get(&mut self, key: &DeltaKey) -> Option<Arc<DeltaResult>> {
        if let Some(hit) = self.cache.get(key) {
            return Some(Arc::clone(hit));
        }
        if let Some((until, res)) = self.transient_errors.get(key) {
            if Instant::now() < *until {
                return Some(Arc::clone(res));
            }
            self.transient_errors.remove(key);
        }
        None
    }

    /// Enqueues a delta computation at `priority` unless already cached or in-flight.
    pub fn request(&mut self, key: DeltaKey, priority: Priority) {
        if self.cache.contains_key(&key) {
            return;
        }
        if let Some((until, _)) = self.transient_errors.get(&key) {
            if Instant::now() < *until {
                return;
            }
            self.transient_errors.remove(&key);
        }
        if self.shared.shutdown.load(Ordering::Acquire) {
            return;
        }

        let epoch = self.shared.viewport_epoch.load(Ordering::Acquire);
        let mut state = self
            .shared
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());

        if state.in_flight.contains(&key) {
            // Promote priority or refresh viewport epoch if still sitting in the queue.
            let should_promote = state.queued.get(&key).is_some_and(|meta| {
                priority < meta.priority
                    || (priority == Priority::Visible && epoch > meta.epoch)
            });
            if should_promote {
                let seq = state.next_seq;
                state.next_seq = state.next_seq.wrapping_add(1);
                state.queued.insert(
                    key.clone(),
                    QueuedMeta {
                        priority,
                        epoch,
                        seq,
                    },
                );
                // Enforce MAX_QUEUE_LEN even on priority promotion by compacting superseded entries.
                if state.heap.len() >= MAX_QUEUE_LEN {
                    compact_queue_heap(&mut state);
                }
                if state.heap.len() < MAX_QUEUE_LEN {
                    state.heap.push(QueuedJob {
                        key,
                        priority,
                        enqueued_epoch: epoch,
                        seq,
                    });
                    self.shared.cvar.notify_one();
                }
            }
            return;
        }

        if state.heap.len() >= MAX_QUEUE_LEN {
            compact_queue_heap(&mut state);
        }
        if state.heap.len() >= MAX_QUEUE_LEN {
            if priority == Priority::Prefetch || !evict_lower_priority(&mut state, priority) {
                return;
            }
        }

        let seq = state.next_seq;
        state.next_seq = state.next_seq.wrapping_add(1);
        state.in_flight.insert(key.clone());
        state.queued.insert(
            key.clone(),
            QueuedMeta {
                priority,
                epoch,
                seq,
            },
        );
        state.heap.push(QueuedJob {
            key,
            priority,
            enqueued_epoch: epoch,
            seq,
        });
        self.shared.cvar.notify_one();
    }

    /// Returns a cached `DeltaResult` in O(1), or schedules computation at `priority`.
    pub fn get_or_request(
        &mut self,
        key: DeltaKey,
        priority: Priority,
    ) -> Option<Arc<DeltaResult>> {
        if let Some(hit) = self.get(&key) {
            return Some(hit);
        }
        self.request(key, priority);
        None
    }

    /// Advances the viewport epoch so stale scrolled-past `Visible` jobs are skipped.
    pub fn bump_viewport_epoch(&self) {
        self.shared.viewport_epoch.fetch_add(1, Ordering::AcqRel);
    }

    /// Returns a cached GPU texture or uploads it (budgeted at max 2 uploads per frame).
    /// Accepts `&Arc<ColorImage>` to upload with zero pixel-buffer cloning.
    pub fn get_or_upload_texture(
        &mut self,
        ctx: &egui::Context,
        cache_id: &str,
        image: &Arc<ColorImage>,
    ) -> Option<TextureHandle> {
        self.textures.get_or_upload(
            ctx,
            cache_id,
            image,
            &mut self.deferred_repaint_requested,
        )
    }

    /// Signals all workers to stop, interrupts active SQLite queries, wakes workers,
    /// and detaches any in-progress worker without blocking the UI thread.
    pub fn shutdown(&mut self) {
        self.shared.shutdown.store(true, Ordering::Release);
        {
            let slots = self
                .shared
                .interrupts
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            for handle in slots.iter().flatten() {
                handle.interrupt();
            }
        }
        {
            let mut state = self
                .shared
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            state.heap.clear();
            state.queued.clear();
            state.in_flight.clear();
            self.shared.cvar.notify_all();
        }
        for handle in self.workers.drain(..) {
            if handle.is_finished() {
                let _ = handle.join();
            }
            // Otherwise detach cleanly so workspace switches / shutdown never freeze the UI thread;
            // the shutdown flag + SQLite InterruptHandle abort workers immediately.
        }
    }
}

impl Drop for DeltaService {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// Drops obsolete superseded entries from `state.heap` so heap size matches live `queued` entries.
fn compact_queue_heap(state: &mut QueueState) {
    let mut live = Vec::with_capacity(state.queued.len().min(MAX_QUEUE_LEN));
    for job in state.heap.drain() {
        if state
            .queued
            .get(&job.key)
            .is_some_and(|meta| meta.seq == job.seq)
        {
            live.push(job);
        }
    }
    state.heap = BinaryHeap::from(live);
}

/// Evicts one strictly lower-priority queued job so higher-priority work can enter without
/// exceeding `MAX_QUEUE_LEN`. Returns `true` if a slot was freed.
fn evict_lower_priority(state: &mut QueueState, incoming: Priority) -> bool {
    let victim = state
        .queued
        .iter()
        .filter(|(_, meta)| meta.priority > incoming)
        .max_by(|(_, a), (_, b)| a.priority.cmp(&b.priority).then_with(|| b.seq.cmp(&a.seq)))
        .map(|(k, _)| k.clone());
    let Some(victim_key) = victim else {
        return false;
    };
    state.queued.remove(&victim_key);
    state.in_flight.remove(&victim_key);
    compact_queue_heap(state);
    state.heap.len() < MAX_QUEUE_LEN
}

fn open_readonly_db(root: &Path) -> Result<Connection, rusqlite::Error> {
    let db_path = if root.is_file() {
        root.to_path_buf()
    } else {
        root.join("neural.sqlite")
    };
    let conn = Connection::open_with_flags(
        &db_path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    let _ = conn.busy_timeout(Duration::from_millis(2500));
    let _ = conn.execute_batch(
        "PRAGMA query_only = ON;\n\
         PRAGMA trusted_schema = OFF;\n\
         PRAGMA temp_store = MEMORY;\n\
         PRAGMA cache_size = -16384;\n\
         PRAGMA mmap_size = 2147418112;",
    );
    Ok(conn)
}

/// RAII guard ensuring `key` is always removed from `in_flight` on panic, shutdown,
/// or send failure unless explicitly disarmed after handing off to the UI channel.
struct InFlightGuard {
    shared: Arc<SharedQueue>,
    key: Option<DeltaKey>,
}

impl InFlightGuard {
    fn new(shared: Arc<SharedQueue>, key: DeltaKey) -> Self {
        Self {
            shared,
            key: Some(key),
        }
    }

    fn disarm(&mut self) {
        self.key = None;
    }
}

impl Drop for InFlightGuard {
    fn drop(&mut self) {
        if let Some(key) = self.key.take() {
            let mut state = self
                .shared
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            state.in_flight.remove(&key);
            state.queued.remove(&key);
        }
    }
}

struct InterruptSlotGuard {
    shared: Arc<SharedQueue>,
    worker_idx: usize,
}

impl InterruptSlotGuard {
    fn set(&self, handle: Option<InterruptHandle>) {
        let mut slots = self
            .shared
            .interrupts
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(slot) = slots.get_mut(self.worker_idx) {
            *slot = handle;
        }
    }
}

impl Drop for InterruptSlotGuard {
    fn drop(&mut self) {
        self.set(None);
    }
}

fn transient_summary(key: &DeltaKey, headline: &str, badge: &str, detail: String) -> DeltaResult {
    let heap_bytes = key.path.len() + key.curr_digest.len() + detail.len() + 192;
    DeltaResult {
        key: key.clone(),
        headline: headline.to_owned(),
        chips: vec![(badge.to_owned(), Color32::from_rgb(160, 166, 172))],
        visual: DeltaVisual::SummaryOnly { detail },
        heap_bytes,
    }
}

fn worker_loop(
    worker_idx: usize,
    shared: Arc<SharedQueue>,
    root: PathBuf,
    ctx: egui::Context,
    tx: mpsc::Sender<WorkerOutcome>,
) {
    let mut conn: Option<Connection> = None;
    let interrupt_guard = InterruptSlotGuard {
        shared: Arc::clone(&shared),
        worker_idx,
    };

    loop {
        let job = {
            let mut state = shared
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());

            loop {
                if shared.shutdown.load(Ordering::Acquire) {
                    return;
                }
                let Some(candidate) = state.heap.pop() else {
                    state = shared
                        .cvar
                        .wait(state)
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                    continue;
                };

                // Skip obsolete heap entries superseded by priority promotion or epoch refresh.
                let is_current = state
                    .queued
                    .get(&candidate.key)
                    .is_some_and(|meta| meta.seq == candidate.seq);
                if !is_current {
                    continue;
                }
                state.queued.remove(&candidate.key);

                // Skip stale scrolled-past Visible jobs before touching SQLite.
                if candidate.priority == Priority::Visible
                    && candidate.enqueued_epoch < shared.viewport_epoch.load(Ordering::Acquire)
                {
                    state.in_flight.remove(&candidate.key);
                    continue;
                }

                break candidate;
            }
        };

        let mut in_flight_guard = InFlightGuard::new(Arc::clone(&shared), job.key.clone());

        if shared.shutdown.load(Ordering::Acquire) {
            return;
        }

        if conn.is_none() {
            match open_readonly_db(&root) {
                Ok(opened) => {
                    interrupt_guard.set(Some(opened.get_interrupt_handle()));
                    conn = Some(opened);
                    if shared.shutdown.load(Ordering::Acquire) {
                        return;
                    }
                }
                Err(_) => {
                    interrupt_guard.set(None);
                }
            }
        }

        let job_key = job.key.clone();
        let outcome = catch_unwind(AssertUnwindSafe(|| match conn.as_ref() {
            Some(db) => match compute_delta_checked(db, &job_key) {
                Ok(res) => Ok((res, true)),
                Err(err) => Err(err),
            },
            None => Ok((
                transient_summary(
                    &job_key,
                    "Store unavailable",
                    "Unavailable",
                    "Workspace SQLite store is not available yet.".to_owned(),
                ),
                false,
            )),
        }));

        let (result, cacheable) = match outcome {
            Ok(Ok((res, cacheable))) => (res, cacheable),
            Ok(Err(sqlite_err)) => {
                // Reset connection so the worker reconnects cleanly on the next job.
                conn = None;
                interrupt_guard.set(None);
                if shared.shutdown.load(Ordering::Acquire) {
                    return;
                }
                (
                    transient_summary(
                        &job_key,
                        "Store unavailable",
                        "Retry",
                        format!("Temporary SQLite read error (will retry): {sqlite_err}"),
                    ),
                    false,
                )
            }
            Err(_panic) => {
                conn = None;
                interrupt_guard.set(None);
                if shared.shutdown.load(Ordering::Acquire) {
                    return;
                }
                (
                    transient_summary(
                        &job_key,
                        "Delta unavailable",
                        "Recovered",
                        "Visual diff worker recovered from an unexpected error while inspecting this revision."
                            .to_owned(),
                    ),
                    false,
                )
            }
        };

        if shared.shutdown.load(Ordering::Acquire) {
            return;
        }

        if tx
            .send(WorkerOutcome {
                result: Arc::new(result),
                cacheable,
            })
            .is_err()
        {
            return;
        }
        // Handed off cleanly to the UI channel; `poll_results` will remove `key` from `in_flight`.
        in_flight_guard.disarm();
        // Only wake the UI when a freshly computed DeltaResult is actually delivered.
        ctx.request_repaint();
    }
}
