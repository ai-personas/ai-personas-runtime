//! The author's prose stays intact. File and package actions resolve in this workspace.
use super::*;
use document::edition_links::{self, Kind, Link};
use std::{
    collections::HashMap,
    sync::{Mutex, OnceLock},
};

const MAX_CACHED_EDITIONS: usize = 256;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct TextKey {
    len: usize,
    hash_a: u64,
    hash_b: u64,
}

fn text_key(text: &str) -> TextKey {
    const K1: u64 = 0x517cc1b727220a95;
    const K2: u64 = 0x9e3779b97f4a7c15;
    let bytes = text.as_bytes();
    let mut a: u64 = 0xcbf29ce484222325 ^ (bytes.len() as u64);
    let mut b: u64 = 0x84222325cbf29ce4 ^ (bytes.len() as u64).rotate_left(32);
    let mut chunks = bytes.chunks_exact(8);
    for chunk in &mut chunks {
        let word = u64::from_le_bytes(chunk.try_into().unwrap());
        a = a.rotate_left(5).wrapping_add(word).wrapping_mul(K1);
        b = (b ^ word).wrapping_mul(K2).rotate_left(11);
    }
    let rem = chunks.remainder();
    if !rem.is_empty() {
        let mut tail = [0u8; 8];
        tail[..rem.len()].copy_from_slice(rem);
        let word = u64::from_le_bytes(tail);
        a = a.rotate_left(5).wrapping_add(word).wrapping_mul(K1);
        b = (b ^ word).wrapping_mul(K2).rotate_left(11);
    }
    a ^= a >> 33;
    a = a.wrapping_mul(0xff51afd7ed558ccd);
    a ^= a >> 33;
    b ^= b >> 30;
    b = b.wrapping_mul(0xbf58476d1ce4e5b9);
    b ^= b >> 27;
    TextKey {
        len: bytes.len(),
        hash_a: a,
        hash_b: b,
    }
}

#[derive(Default)]
struct EditionCache {
    entries: HashMap<TextKey, (u64, Arc<Vec<Link>>)>,
    clock: u64,
}

impl EditionCache {
    fn get(&mut self, key: &TextKey) -> Option<Arc<Vec<Link>>> {
        let entry = self.entries.get_mut(key)?;
        self.clock = self.clock.wrapping_add(1);
        entry.0 = self.clock;
        Some(Arc::clone(&entry.1))
    }

    fn insert(&mut self, key: TextKey, links: Arc<Vec<Link>>) {
        self.clock = self.clock.wrapping_add(1);
        let stamp = self.clock;
        if self.entries.len() >= MAX_CACHED_EDITIONS && !self.entries.contains_key(&key) {
            if let Some(evict) = self
                .entries
                .iter()
                .min_by_key(|(_, (used, _))| *used)
                .map(|(&k, _)| k)
            {
                self.entries.remove(&evict);
            }
        }
        self.entries.insert(key, (stamp, links));
    }
}

static EDITION_CACHE: OnceLock<Mutex<EditionCache>> = OnceLock::new();

fn cached_links(text: &str) -> Arc<Vec<Link>> {
    let key = text_key(text);
    let cache = EDITION_CACHE.get_or_init(|| Mutex::new(EditionCache::default()));
    if let Some(hit) = cache.lock().unwrap_or_else(|e| e.into_inner()).get(&key) {
        return hit;
    }
    let parsed = Arc::new(edition_links::collect(text));
    cache
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(key, Arc::clone(&parsed));
    parsed
}

pub(super) fn show(
    ui: &mut Ui,
    text: &str,
    assets: &[Value],
    deliveries: &[Value],
) -> Option<String> {
    if !text.contains("asset:") && !text.contains("delivery:") {
        return None;
    }
    // Only parsed destinations and labels are cached. A link may be an older edition
    // absent from the current catalogue; opening it still looks up its exact handle.
    let links = cached_links(text);
    let mut chosen = None;
    for link in links.iter() {
        let reference = link.reference.as_str();
        let (kind, icon, name) = match link.kind {
            Kind::File => (
                "File",
                Icon::Files,
                assets
                    .iter()
                    .find(|r| r["reference"] == reference)
                    .and_then(|r| r["body"]["path"].as_str()),
            ),
            Kind::Package => (
                "Package",
                Icon::Folder,
                deliveries
                    .iter()
                    .find(|r| inbox::handle(r) == reference)
                    .and_then(|r| r["body"]["title"].as_str()),
            ),
        };
        let name = name
            .or_else(|| (!link.label.trim().is_empty()).then(|| link.label.trim()))
            .unwrap_or("Open edition");
        ui.push_id(reference, |ui| {
            ui.horizontal(|ui| {
                let p = theme::palette(ui);
                theme::glyph(ui, icon, p.accent);
                ui.label(design::caption(
                    &format!("{kind} · v{}", link.revision),
                    p.muted,
                ));
                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
                if ui
                    .link(name)
                    .on_hover_text(format!(
                        "Open {kind} revision {} in Studio\n{reference}",
                        link.revision
                    ))
                    .clicked()
                {
                    chosen = Some(reference.to_owned());
                }
            });
        });
    }
    chosen
}

impl App {
    pub(super) fn message_editions(&self, ui: &mut Ui, text: &str) -> Option<String> {
        show(ui, text, &self.snapshot.assets, self.records("deliveries"))
    }

    pub(super) fn open_message_edition(&mut self, ctx: &egui::Context, reference: String) {
        if reference.starts_with("delivery:") {
            self.open_issued_package(ctx, &reference);
        } else {
            self.open_resource(ctx, reference);
        }
    }
}
