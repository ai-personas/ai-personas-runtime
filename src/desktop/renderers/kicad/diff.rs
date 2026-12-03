//! Semantic KiCad PCB & Schematic visual diff engine and reusable vector painters.
//!
//! Used by both `src/desktop/delta/` (Change Map / Visual Diff Studio) and
//! `file_history` (timeline thumbnails and interactive revision compare).

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use eframe::egui::{
    self, Align, Color32, CornerRadius, CursorIcon, FontId, Margin, Pos2, Rect, RichText, Sense,
    Shape, Stroke, StrokeKind, Ui, UiBuilder, Vec2,
};

use super::canvas::{
    self, nice_scale_bar_mm, paint_pcb_graphic, paint_pcb_pad, paint_pcb_track, paint_pcb_via,
    paint_sch_label_flag, paint_sch_prim, paint_zone_fill, scale_alpha, with_alpha, ViewportXform,
};
use super::geom::{self, BBox};
use super::model::{
    LabelKind, PadKind, PcbDoc, PcbFootprint, PcbGraphic, PcbTrack, PcbVia, PcbZone, SchLabel,
    SchSymbol, SchWire, SchematicDoc,
};
use super::palette::{self, SchPalette};
use super::{parse_pcb, parse_sch};
use crate::desktop::theme;

const MIN_ZOOM: f32 = 0.15;
const MAX_ZOOM: f32 = 64.0;
const HUD_INSET: f32 = 8.0;
const THUMB_UNCHANGED_MAX: usize = 1200;

// ---------------------------------------------------------------------------
// Public Semantic Diff Data Model
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub enum KicadDiff {
    Pcb(PcbDiff),
    Schematic(SchDiff),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiffOverlayMode {
    Composite,
    Wipe,
    Blink,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiffStatus {
    Added,
    Removed,
    Modified,
}

impl DiffStatus {
    pub fn color(self) -> Color32 {
        match self {
            Self::Added => palette::DIFF_ADDED,
            Self::Removed => palette::DIFF_REMOVED,
            Self::Modified => palette::DIFF_MODIFIED,
        }
    }

    pub fn symbol(self) -> &'static str {
        match self {
            Self::Added => "+",
            Self::Removed => "−",
            Self::Modified => "~",
        }
    }
}

#[derive(Clone, Debug)]
pub struct DiffChangeItem {
    pub category: String,
    pub label: String,
    pub detail: String,
    pub status: DiffStatus,
    pub bbox: BBox,
}

#[derive(Clone, Debug)]
pub struct PcbDiff {
    pub before: Arc<PcbDoc>,
    pub after: Arc<PcbDoc>,
    pub added_tracks: usize,
    pub removed_tracks: usize,
    pub added_vias: usize,
    pub removed_vias: usize,
    pub added_footprints: usize,
    pub removed_footprints: usize,
    pub moved_footprints: usize,
    pub modified_zones: usize,
    pub items: Vec<DiffChangeItem>,
    pub track_status_after: Vec<Option<DiffStatus>>,
    pub track_status_before: Vec<Option<DiffStatus>>,
    pub via_status_after: Vec<Option<DiffStatus>>,
    pub via_status_before: Vec<Option<DiffStatus>>,
    pub fp_status_after: Vec<Option<DiffStatus>>,
    pub fp_status_before: Vec<Option<DiffStatus>>,
    pub fp_move_vectors: Vec<([f64; 2], [f64; 2], String)>,
    pub changed_bbox: BBox,
    pub bounds: BBox,
}

#[derive(Clone, Debug)]
pub struct SchDiff {
    pub before: Arc<SchematicDoc>,
    pub after: Arc<SchematicDoc>,
    pub added_symbols: usize,
    pub removed_symbols: usize,
    pub modified_symbols: usize,
    pub added_wires: usize,
    pub removed_wires: usize,
    pub added_labels: usize,
    pub removed_labels: usize,
    pub items: Vec<DiffChangeItem>,
    pub sym_status_after: Vec<Option<DiffStatus>>,
    pub sym_status_before: Vec<Option<DiffStatus>>,
    pub wire_status_after: Vec<Option<DiffStatus>>,
    pub wire_status_before: Vec<Option<DiffStatus>>,
    pub label_status_after: Vec<Option<DiffStatus>>,
    pub label_status_before: Vec<Option<DiffStatus>>,
    pub sym_move_vectors: Vec<([f64; 2], [f64; 2], String)>,
    pub changed_bbox: BBox,
    pub bounds: BBox,
}

impl KicadDiff {
    pub fn summary_line(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        match self {
            Self::Pcb(d) => {
                if d.added_tracks > 0 {
                    parts.push(format!("+{} {}", d.added_tracks, plural(d.added_tracks, "track", "tracks")));
                }
                if d.removed_tracks > 0 {
                    parts.push(format!("-{} {}", d.removed_tracks, plural(d.removed_tracks, "track", "tracks")));
                }
                if d.added_vias > 0 {
                    parts.push(format!("+{} {}", d.added_vias, plural(d.added_vias, "via", "vias")));
                }
                if d.removed_vias > 0 {
                    parts.push(format!("-{} {}", d.removed_vias, plural(d.removed_vias, "via", "vias")));
                }
                if d.added_footprints > 0 {
                    parts.push(format!("+{} {}", d.added_footprints, plural(d.added_footprints, "part", "parts")));
                }
                if d.removed_footprints > 0 {
                    parts.push(format!("-{} {}", d.removed_footprints, plural(d.removed_footprints, "part", "parts")));
                }
                if d.moved_footprints > 0 {
                    parts.push(format!("~{} moved", d.moved_footprints));
                }
                if d.modified_zones > 0 {
                    parts.push(format!("~{} {}", d.modified_zones, plural(d.modified_zones, "zone", "zones")));
                }
            }
            Self::Schematic(d) => {
                if d.added_symbols > 0 {
                    parts.push(format!("+{} {}", d.added_symbols, plural(d.added_symbols, "symbol", "symbols")));
                }
                if d.removed_symbols > 0 {
                    parts.push(format!("-{} {}", d.removed_symbols, plural(d.removed_symbols, "symbol", "symbols")));
                }
                if d.modified_symbols > 0 {
                    parts.push(format!("~{} modified", d.modified_symbols));
                }
                if d.added_wires > 0 {
                    parts.push(format!("+{} {}", d.added_wires, plural(d.added_wires, "wire", "wires")));
                }
                if d.removed_wires > 0 {
                    parts.push(format!("-{} {}", d.removed_wires, plural(d.removed_wires, "wire", "wires")));
                }
                if d.added_labels > 0 {
                    parts.push(format!("+{} {}", d.added_labels, plural(d.added_labels, "label", "labels")));
                }
                if d.removed_labels > 0 {
                    parts.push(format!("-{} {}", d.removed_labels, plural(d.removed_labels, "label", "labels")));
                }
            }
        }
        if parts.is_empty() {
            "No geometric circuit changes".to_owned()
        } else {
            parts.join(" · ")
        }
    }

    pub fn summary_chips(&self) -> Vec<(String, Color32)> {
        let mut chips = Vec::new();
        match self {
            Self::Pcb(d) => {
                let added = d.added_tracks + d.added_vias + d.added_footprints;
                let removed = d.removed_tracks + d.removed_vias + d.removed_footprints;
                let modified = d.moved_footprints + d.modified_zones;
                if added > 0 {
                    chips.push((format!("+{added}"), palette::DIFF_ADDED));
                }
                if removed > 0 {
                    chips.push((format!("-{removed}"), palette::DIFF_REMOVED));
                }
                if modified > 0 {
                    chips.push((format!("~{modified}"), palette::DIFF_MODIFIED));
                }
            }
            Self::Schematic(d) => {
                let added = d.added_symbols + d.added_wires + d.added_labels;
                let removed = d.removed_symbols + d.removed_wires + d.removed_labels;
                let modified = d.modified_symbols;
                if added > 0 {
                    chips.push((format!("+{added}"), palette::DIFF_ADDED));
                }
                if removed > 0 {
                    chips.push((format!("-{removed}"), palette::DIFF_REMOVED));
                }
                if modified > 0 {
                    chips.push((format!("~{modified}"), palette::DIFF_MODIFIED));
                }
            }
        }
        chips
    }

    pub fn items(&self) -> &[DiffChangeItem] {
        match self {
            Self::Pcb(d) => &d.items,
            Self::Schematic(d) => &d.items,
        }
    }

    pub fn changed_bbox(&self) -> BBox {
        match self {
            Self::Pcb(d) => d.changed_bbox,
            Self::Schematic(d) => d.changed_bbox,
        }
    }

    pub fn bounds(&self) -> BBox {
        match self {
            Self::Pcb(d) => d.bounds,
            Self::Schematic(d) => d.bounds,
        }
    }

    pub fn has_changes(&self) -> bool {
        match self {
            Self::Pcb(d) => {
                d.added_tracks > 0
                    || d.removed_tracks > 0
                    || d.added_vias > 0
                    || d.removed_vias > 0
                    || d.added_footprints > 0
                    || d.removed_footprints > 0
                    || d.moved_footprints > 0
                    || d.modified_zones > 0
            }
            Self::Schematic(d) => {
                d.added_symbols > 0
                    || d.removed_symbols > 0
                    || d.modified_symbols > 0
                    || d.added_wires > 0
                    || d.removed_wires > 0
                    || d.added_labels > 0
                    || d.removed_labels > 0
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Semantic Diff Computation
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct TrackKey {
    p0: (i64, i64),
    p1: (i64, i64),
    mid: (i64, i64),
    layer: String,
    width_10um: i64,
    is_arc: bool,
}

fn track_key(tr: &PcbTrack) -> TrackKey {
    let first = tr.pts.first().copied().unwrap_or([0.0, 0.0]);
    let last = tr.pts.last().copied().unwrap_or(first);
    let q0 = (geom::quantize_um(first[0]), geom::quantize_um(first[1]));
    let q1 = (geom::quantize_um(last[0]), geom::quantize_um(last[1]));
    let (p0, p1) = if q0 <= q1 { (q0, q1) } else { (q1, q0) };
    let mid = if tr.pts.len() > 2 {
        let m = tr.pts[tr.pts.len() / 2];
        (geom::quantize_um(m[0]), geom::quantize_um(m[1]))
    } else {
        (0, 0)
    };
    TrackKey {
        p0,
        p1,
        mid,
        layer: tr.layer.clone(),
        width_10um: geom::quantize_um(tr.width) / 10,
        is_arc: tr.is_arc,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct ViaKey {
    x: i64,
    y: i64,
    size_10um: i64,
    drill_10um: i64,
}

fn via_key(v: &PcbVia) -> ViaKey {
    ViaKey {
        x: geom::quantize_um(v.at[0]),
        y: geom::quantize_um(v.at[1]),
        size_10um: geom::quantize_um(v.size) / 10,
        drill_10um: geom::quantize_um(v.drill) / 10,
    }
}

pub fn compute_pcb_diff(before: Arc<PcbDoc>, after: Arc<PcbDoc>) -> PcbDiff {
    let mut changed_bbox = BBox::empty();
    let mut bounds = BBox::empty();
    bounds.include_bbox(before.bounds);
    bounds.include_bbox(after.bounds);
    bounds.include_bbox(before.edge_cuts_bbox);
    bounds.include_bbox(after.edge_cuts_bbox);

    // 1. Tracks (1 um quantized endpoint multiset matching)
    let mut track_status_before = vec![None; before.tracks.len()];
    let mut track_status_after = vec![None; after.tracks.len()];
    let mut before_tracks_map: HashMap<TrackKey, Vec<usize>> =
        HashMap::with_capacity(before.tracks.len());
    for (bi, tr) in before.tracks.iter().enumerate() {
        before_tracks_map.entry(track_key(tr)).or_default().push(bi);
    }

    let mut added_tracks = 0usize;
    let mut added_track_nets: BTreeMap<String, (usize, BBox)> = BTreeMap::new();
    for (ai, tr) in after.tracks.iter().enumerate() {
        let key = track_key(tr);
        let matched = before_tracks_map
            .get_mut(&key)
            .and_then(Vec::pop)
            .is_some();
        if !matched {
            track_status_after[ai] = Some(DiffStatus::Added);
            added_tracks += 1;
            let bb = tr.bbox.expand(tr.width.max(0.25));
            changed_bbox.include_bbox(bb);
            let net_name = after
                .nets
                .get(&tr.net_id)
                .filter(|s| !s.is_empty())
                .cloned()
                .unwrap_or_else(|| tr.layer.clone());
            let entry = added_track_nets
                .entry(net_name)
                .or_insert_with(|| (0, BBox::empty()));
            entry.0 += 1;
            entry.1.include_bbox(bb);
        }
    }

    let mut removed_tracks = 0usize;
    let mut removed_track_nets: BTreeMap<String, (usize, BBox)> = BTreeMap::new();
    for remaining in before_tracks_map.into_values() {
        for bi in remaining {
            track_status_before[bi] = Some(DiffStatus::Removed);
            removed_tracks += 1;
            let tr = &before.tracks[bi];
            let bb = tr.bbox.expand(tr.width.max(0.25));
            changed_bbox.include_bbox(bb);
            let net_name = before
                .nets
                .get(&tr.net_id)
                .filter(|s| !s.is_empty())
                .cloned()
                .unwrap_or_else(|| tr.layer.clone());
            let entry = removed_track_nets
                .entry(net_name)
                .or_insert_with(|| (0, BBox::empty()));
            entry.0 += 1;
            entry.1.include_bbox(bb);
        }
    }

    // 2. Vias (1 um quantized position matching)
    let mut via_status_before = vec![None; before.vias.len()];
    let mut via_status_after = vec![None; after.vias.len()];
    let mut before_vias_map: HashMap<ViaKey, Vec<usize>> =
        HashMap::with_capacity(before.vias.len());
    for (bi, v) in before.vias.iter().enumerate() {
        before_vias_map.entry(via_key(v)).or_default().push(bi);
    }

    let mut added_vias = 0usize;
    let mut added_via_bb = BBox::empty();
    for (ai, v) in after.vias.iter().enumerate() {
        let matched = before_vias_map
            .get_mut(&via_key(v))
            .and_then(Vec::pop)
            .is_some();
        if !matched {
            via_status_after[ai] = Some(DiffStatus::Added);
            added_vias += 1;
            let r = v.size.max(0.5);
            let bb = BBox {
                min: [v.at[0] - r, v.at[1] - r],
                max: [v.at[0] + r, v.at[1] + r],
                valid: true,
            };
            changed_bbox.include_bbox(bb);
            added_via_bb.include_bbox(bb);
        }
    }

    let mut removed_vias = 0usize;
    let mut removed_via_bb = BBox::empty();
    for remaining in before_vias_map.into_values() {
        for bi in remaining {
            via_status_before[bi] = Some(DiffStatus::Removed);
            removed_vias += 1;
            let v = &before.vias[bi];
            let r = v.size.max(0.5);
            let bb = BBox {
                min: [v.at[0] - r, v.at[1] - r],
                max: [v.at[0] + r, v.at[1] + r],
                valid: true,
            };
            changed_bbox.include_bbox(bb);
            removed_via_bb.include_bbox(bb);
        }
    }

    // 3. Footprints (UUID -> Reference -> proximity matching)
    let mut fp_status_before = vec![None; before.footprints.len()];
    let mut fp_status_after = vec![None; after.footprints.len()];
    let mut matched_before = vec![false; before.footprints.len()];
    let mut matched_after = vec![false; after.footprints.len()];
    let mut fp_pairs: Vec<(usize, usize)> = Vec::new();

    // Tier 1: UUID match
    let mut before_by_uuid: HashMap<&str, Vec<usize>> = HashMap::new();
    for (bi, fp) in before.footprints.iter().enumerate() {
        if !fp.uuid.is_empty() {
            before_by_uuid.entry(fp.uuid.as_str()).or_default().push(bi);
        }
    }
    for (ai, fp) in after.footprints.iter().enumerate() {
        if !fp.uuid.is_empty() {
            if let Some(list) = before_by_uuid.get_mut(fp.uuid.as_str()) {
                if let Some(bi) = list.pop() {
                    matched_before[bi] = true;
                    matched_after[ai] = true;
                    fp_pairs.push((bi, ai));
                }
            }
        }
    }

    // Tier 2: Reference match (prefer nearest if duplicate ref)
    let mut before_by_ref: HashMap<&str, Vec<usize>> = HashMap::new();
    for (bi, fp) in before.footprints.iter().enumerate() {
        if !matched_before[bi] && !fp.reference.is_empty() {
            before_by_ref
                .entry(fp.reference.as_str())
                .or_default()
                .push(bi);
        }
    }
    for (ai, fp) in after.footprints.iter().enumerate() {
        if matched_after[ai] || fp.reference.is_empty() {
            continue;
        }
        if let Some(cands) = before_by_ref.get_mut(fp.reference.as_str()) {
            let best_pos = cands
                .iter()
                .enumerate()
                .filter(|(_, &bi)| !matched_before[bi])
                .min_by(|(_, &b1), (_, &b2)| {
                    let d1 = dist2(before.footprints[b1].at, fp.at);
                    let d2 = dist2(before.footprints[b2].at, fp.at);
                    d1.total_cmp(&d2)
                })
                .map(|(idx, _)| idx);
            if let Some(idx) = best_pos {
                let bi = cands.swap_remove(idx);
                matched_before[bi] = true;
                matched_after[ai] = true;
                fp_pairs.push((bi, ai));
            }
        }
    }

    // Tier 3: Proximity match (same lib_id or value within 5 mm)
    for (ai, fp) in after.footprints.iter().enumerate() {
        if matched_after[ai] {
            continue;
        }
        let mut best: Option<(usize, f64)> = None;
        for (bi, bfp) in before.footprints.iter().enumerate() {
            if matched_before[bi] {
                continue;
            }
            if !fp.lib_id.is_empty() && fp.lib_id != bfp.lib_id {
                continue;
            }
            let d = (fp.at[0] - bfp.at[0]).hypot(fp.at[1] - bfp.at[1]);
            if d <= 5.0 && best.is_none_or(|(_, bd)| d < bd) {
                best = Some((bi, d));
            }
        }
        if let Some((bi, _)) = best {
            matched_before[bi] = true;
            matched_after[ai] = true;
            fp_pairs.push((bi, ai));
        }
    }

    let mut items: Vec<DiffChangeItem> = Vec::new();
    let mut fp_move_vectors: Vec<([f64; 2], [f64; 2], String)> = Vec::new();
    let mut moved_footprints = 0usize;
    let mut added_footprints = 0usize;
    let mut removed_footprints = 0usize;

    for (bi, ai) in fp_pairs {
        let b = &before.footprints[bi];
        let a = &after.footprints[ai];
        let move_dist = (a.at[0] - b.at[0]).hypot(a.at[1] - b.at[1]);
        let rot_delta = angle_diff_deg(b.angle_deg, a.angle_deg);
        let layer_changed = b.layer != a.layer;
        let val_changed = b.value != a.value;
        let lib_changed = b.lib_id != a.lib_id;
        let dnp_changed = b.dnp != a.dnp;

        if move_dist > 0.02 || rot_delta > 0.1 || layer_changed || val_changed || lib_changed || dnp_changed {
            fp_status_before[bi] = Some(DiffStatus::Modified);
            fp_status_after[ai] = Some(DiffStatus::Modified);
            moved_footprints += 1;

            let mut bb = footprint_bbox(b);
            bb.include_bbox(footprint_bbox(a));
            changed_bbox.include_bbox(bb);

            let label = footprint_label(a);
            if move_dist > 0.02 {
                fp_move_vectors.push((b.at, a.at, label.clone()));
            }
            let mut details = Vec::new();
            if move_dist > 0.02 {
                details.push(format!(
                    "Moved {:.2} mm ({:.1}, {:.1}) → ({:.1}, {:.1})",
                    move_dist, b.at[0], b.at[1], a.at[0], a.at[1]
                ));
            }
            if rot_delta > 0.1 {
                details.push(format!("Rotated {:.0}° → {:.0}°", b.angle_deg, a.angle_deg));
            }
            if layer_changed {
                details.push(format!("Layer {} → {}", b.layer, a.layer));
            }
            if val_changed {
                details.push(format!("Value {} → {}", b.value, a.value));
            }
            if lib_changed {
                details.push(format!("Footprint {} → {}", b.lib_id, a.lib_id));
            }
            if dnp_changed {
                details.push(if a.dnp { "Marked DNP".to_owned() } else { "Cleared DNP".to_owned() });
            }
            items.push(DiffChangeItem {
                category: "Footprint".to_owned(),
                label,
                detail: details.join(" · "),
                status: DiffStatus::Modified,
                bbox: bb,
            });
        }
    }

    for (ai, fp) in after.footprints.iter().enumerate() {
        if !matched_after[ai] {
            fp_status_after[ai] = Some(DiffStatus::Added);
            added_footprints += 1;
            let bb = footprint_bbox(fp);
            changed_bbox.include_bbox(bb);
            items.push(DiffChangeItem {
                category: "Footprint".to_owned(),
                label: footprint_label(fp),
                detail: format!("{} ({}) on {}", fp.value, fp.lib_id, fp.layer),
                status: DiffStatus::Added,
                bbox: bb,
            });
        }
    }

    for (bi, fp) in before.footprints.iter().enumerate() {
        if !matched_before[bi] {
            fp_status_before[bi] = Some(DiffStatus::Removed);
            removed_footprints += 1;
            let bb = footprint_bbox(fp);
            changed_bbox.include_bbox(bb);
            items.push(DiffChangeItem {
                category: "Footprint".to_owned(),
                label: footprint_label(fp),
                detail: format!("Removed {} ({}) from {}", fp.value, fp.lib_id, fp.layer),
                status: DiffStatus::Removed,
                bbox: bb,
            });
        }
    }

    // 4. Copper zones comparison
    let modified_zones = diff_pcb_zones(&before.zones, &after.zones, &mut changed_bbox, &mut items);

    // 5. Add net-grouped track and via summary items (capped cleanly for crisp UI)
    for (net, (cnt, bb)) in added_track_nets.into_iter().take(24) {
        items.push(DiffChangeItem {
            category: "Tracks".to_owned(),
            label: net,
            detail: format!("+{cnt} {}", plural(cnt, "segment", "segments")),
            status: DiffStatus::Added,
            bbox: bb,
        });
    }
    for (net, (cnt, bb)) in removed_track_nets.into_iter().take(24) {
        items.push(DiffChangeItem {
            category: "Tracks".to_owned(),
            label: net,
            detail: format!("-{cnt} {}", plural(cnt, "segment", "segments")),
            status: DiffStatus::Removed,
            bbox: bb,
        });
    }
    if added_vias > 0 {
        items.push(DiffChangeItem {
            category: "Vias".to_owned(),
            label: format!("+{added_vias} {}", plural(added_vias, "via", "vias")),
            detail: "Added drill transitions".to_owned(),
            status: DiffStatus::Added,
            bbox: added_via_bb,
        });
    }
    if removed_vias > 0 {
        items.push(DiffChangeItem {
            category: "Vias".to_owned(),
            label: format!("-{removed_vias} {}", plural(removed_vias, "via", "vias")),
            detail: "Removed drill transitions".to_owned(),
            status: DiffStatus::Removed,
            bbox: removed_via_bb,
        });
    }

    if !bounds.valid {
        bounds = BBox {
            min: [-10.0, -10.0],
            max: [10.0, 10.0],
            valid: true,
        };
    }

    PcbDiff {
        before,
        after,
        added_tracks,
        removed_tracks,
        added_vias,
        removed_vias,
        added_footprints,
        removed_footprints,
        moved_footprints,
        modified_zones,
        items,
        track_status_after,
        track_status_before,
        via_status_after,
        via_status_before,
        fp_status_after,
        fp_status_before,
        fp_move_vectors,
        changed_bbox,
        bounds,
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct WireKey {
    p0: (i64, i64),
    p1: (i64, i64),
    mid: (i64, i64),
    len: usize,
    is_bus: bool,
}

fn wire_key(w: &SchWire) -> WireKey {
    let first = w.pts.first().copied().unwrap_or([0.0, 0.0]);
    let last = w.pts.last().copied().unwrap_or(first);
    let q0 = (geom::quantize_um(first[0]), geom::quantize_um(first[1]));
    let q1 = (geom::quantize_um(last[0]), geom::quantize_um(last[1]));
    let (p0, p1) = if q0 <= q1 { (q0, q1) } else { (q1, q0) };
    let mid = if w.pts.len() > 2 {
        let m = w.pts[w.pts.len() / 2];
        (geom::quantize_um(m[0]), geom::quantize_um(m[1]))
    } else {
        (0, 0)
    };
    WireKey {
        p0,
        p1,
        mid,
        len: w.pts.len(),
        is_bus: w.is_bus,
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct LabelKey {
    kind: LabelKind,
    text: String,
    x: i64,
    y: i64,
}

fn label_key(l: &SchLabel) -> LabelKey {
    LabelKey {
        kind: l.kind,
        text: l.text.clone(),
        x: geom::quantize_um(l.at[0]),
        y: geom::quantize_um(l.at[1]),
    }
}

pub fn compute_sch_diff(before: Arc<SchematicDoc>, after: Arc<SchematicDoc>) -> SchDiff {
    let mut changed_bbox = BBox::empty();
    let mut bounds = BBox::empty();
    bounds.include_bbox(before.bounds);
    bounds.include_bbox(after.bounds);
    if !bounds.valid {
        if let Some([pw, ph]) = after.paper_size.or(before.paper_size) {
            bounds = BBox {
                min: [0.0, 0.0],
                max: [pw, ph],
                valid: true,
            };
        } else {
            bounds = BBox {
                min: [0.0, 0.0],
                max: [297.0, 210.0],
                valid: true,
            };
        }
    }

    // 1. Symbols (UUID -> Reference + unit -> lib_id proximity matching)
    let mut sym_status_before = vec![None; before.symbols.len()];
    let mut sym_status_after = vec![None; after.symbols.len()];
    let mut matched_before = vec![false; before.symbols.len()];
    let mut matched_after = vec![false; after.symbols.len()];
    let mut sym_pairs: Vec<(usize, usize)> = Vec::new();

    // Tier 1: UUID
    let mut before_by_uuid: HashMap<&str, Vec<usize>> = HashMap::new();
    for (bi, s) in before.symbols.iter().enumerate() {
        if !s.uuid.is_empty() {
            before_by_uuid.entry(s.uuid.as_str()).or_default().push(bi);
        }
    }
    for (ai, s) in after.symbols.iter().enumerate() {
        if !s.uuid.is_empty() {
            if let Some(list) = before_by_uuid.get_mut(s.uuid.as_str()) {
                if let Some(bi) = list.pop() {
                    matched_before[bi] = true;
                    matched_after[ai] = true;
                    sym_pairs.push((bi, ai));
                }
            }
        }
    }

    // Tier 2: (reference, unit) preferring nearest
    let mut before_by_ref: HashMap<(&str, u32), Vec<usize>> = HashMap::new();
    for (bi, s) in before.symbols.iter().enumerate() {
        if !matched_before[bi] && !s.reference.is_empty() {
            before_by_ref
                .entry((s.reference.as_str(), s.unit))
                .or_default()
                .push(bi);
        }
    }
    for (ai, s) in after.symbols.iter().enumerate() {
        if matched_after[ai] || s.reference.is_empty() {
            continue;
        }
        if let Some(cands) = before_by_ref.get_mut(&(s.reference.as_str(), s.unit)) {
            let best_pos = cands
                .iter()
                .enumerate()
                .filter(|(_, &bi)| !matched_before[bi])
                .min_by(|(_, &b1), (_, &b2)| {
                    dist2(before.symbols[b1].at, s.at).total_cmp(&dist2(before.symbols[b2].at, s.at))
                })
                .map(|(idx, _)| idx);
            if let Some(idx) = best_pos {
                let bi = cands.swap_remove(idx);
                matched_before[bi] = true;
                matched_after[ai] = true;
                sym_pairs.push((bi, ai));
            }
        }
    }

    // Tier 3: Proximity match (same lib_id within 5 mm)
    for (ai, s) in after.symbols.iter().enumerate() {
        if matched_after[ai] {
            continue;
        }
        let mut best: Option<(usize, f64)> = None;
        for (bi, bs) in before.symbols.iter().enumerate() {
            if matched_before[bi] || s.lib_id != bs.lib_id {
                continue;
            }
            let d = (s.at[0] - bs.at[0]).hypot(s.at[1] - bs.at[1]);
            if d <= 5.0 && best.is_none_or(|(_, bd)| d < bd) {
                best = Some((bi, d));
            }
        }
        if let Some((bi, _)) = best {
            matched_before[bi] = true;
            matched_after[ai] = true;
            sym_pairs.push((bi, ai));
        }
    }

    let mut items: Vec<DiffChangeItem> = Vec::new();
    let mut sym_move_vectors: Vec<([f64; 2], [f64; 2], String)> = Vec::new();
    let mut added_symbols = 0usize;
    let mut removed_symbols = 0usize;
    let mut modified_symbols = 0usize;

    for (bi, ai) in sym_pairs {
        let b = &before.symbols[bi];
        let a = &after.symbols[ai];
        let move_dist = (a.at[0] - b.at[0]).hypot(a.at[1] - b.at[1]);
        let rot_delta = angle_diff_deg(b.angle_deg, a.angle_deg);
        let mirror_changed = b.mirror_x != a.mirror_x || b.mirror_y != a.mirror_y;
        let val_changed = b.value != a.value;
        let fp_changed = b.footprint != a.footprint;
        let lib_changed = b.lib_id != a.lib_id;
        let dnp_changed = b.dnp != a.dnp;

        if move_dist > 0.05
            || rot_delta > 0.1
            || mirror_changed
            || val_changed
            || fp_changed
            || lib_changed
            || dnp_changed
        {
            sym_status_before[bi] = Some(DiffStatus::Modified);
            sym_status_after[ai] = Some(DiffStatus::Modified);
            modified_symbols += 1;

            let mut bb = symbol_bbox(b);
            bb.include_bbox(symbol_bbox(a));
            changed_bbox.include_bbox(bb);

            let label = symbol_label(a);
            if move_dist > 0.05 {
                sym_move_vectors.push((b.at, a.at, label.clone()));
            }
            let mut details = Vec::new();
            if val_changed {
                details.push(format!("Value {} → {}", b.value, a.value));
            }
            if fp_changed {
                details.push(format!("Footprint {} → {}", b.footprint, a.footprint));
            }
            if lib_changed {
                details.push(format!("Lib {} → {}", b.lib_id, a.lib_id));
            }
            if move_dist > 0.05 {
                details.push(format!("Moved {:.1} mm", move_dist));
            }
            if rot_delta > 0.1 || mirror_changed {
                details.push(format!("Orientation {:.0}° → {:.0}°", b.angle_deg, a.angle_deg));
            }
            if dnp_changed {
                details.push(if a.dnp { "Marked DNP".to_owned() } else { "Cleared DNP".to_owned() });
            }
            items.push(DiffChangeItem {
                category: "Symbol".to_owned(),
                label,
                detail: details.join(" · "),
                status: DiffStatus::Modified,
                bbox: bb,
            });
        }
    }

    for (ai, s) in after.symbols.iter().enumerate() {
        if !matched_after[ai] {
            sym_status_after[ai] = Some(DiffStatus::Added);
            added_symbols += 1;
            let bb = symbol_bbox(s);
            changed_bbox.include_bbox(bb);
            items.push(DiffChangeItem {
                category: "Symbol".to_owned(),
                label: symbol_label(s),
                detail: format!("{} ({})", s.value, s.lib_id),
                status: DiffStatus::Added,
                bbox: bb,
            });
        }
    }

    for (bi, s) in before.symbols.iter().enumerate() {
        if !matched_before[bi] {
            sym_status_before[bi] = Some(DiffStatus::Removed);
            removed_symbols += 1;
            let bb = symbol_bbox(s);
            changed_bbox.include_bbox(bb);
            items.push(DiffChangeItem {
                category: "Symbol".to_owned(),
                label: symbol_label(s),
                detail: format!("Removed {} ({})", s.value, s.lib_id),
                status: DiffStatus::Removed,
                bbox: bb,
            });
        }
    }

    // 2. Wires (1 um quantized segment multiset matching)
    let mut wire_status_before = vec![None; before.wires.len()];
    let mut wire_status_after = vec![None; after.wires.len()];
    let mut before_wires_map: HashMap<WireKey, Vec<usize>> =
        HashMap::with_capacity(before.wires.len());
    for (bi, w) in before.wires.iter().enumerate() {
        before_wires_map.entry(wire_key(w)).or_default().push(bi);
    }

    let mut added_wires = 0usize;
    let mut added_wire_bb = BBox::empty();
    for (ai, w) in after.wires.iter().enumerate() {
        let matched = before_wires_map
            .get_mut(&wire_key(w))
            .and_then(Vec::pop)
            .is_some();
        if !matched {
            wire_status_after[ai] = Some(DiffStatus::Added);
            added_wires += 1;
            let bb = w.bbox.expand(0.6);
            changed_bbox.include_bbox(bb);
            added_wire_bb.include_bbox(bb);
        }
    }

    let mut removed_wires = 0usize;
    let mut removed_wire_bb = BBox::empty();
    for remaining in before_wires_map.into_values() {
        for bi in remaining {
            wire_status_before[bi] = Some(DiffStatus::Removed);
            removed_wires += 1;
            let bb = before.wires[bi].bbox.expand(0.6);
            changed_bbox.include_bbox(bb);
            removed_wire_bb.include_bbox(bb);
        }
    }

    // 3. Labels (1 um quantized matching)
    let mut label_status_before = vec![None; before.labels.len()];
    let mut label_status_after = vec![None; after.labels.len()];
    let mut before_labels_map: HashMap<LabelKey, Vec<usize>> =
        HashMap::with_capacity(before.labels.len());
    for (bi, l) in before.labels.iter().enumerate() {
        before_labels_map.entry(label_key(l)).or_default().push(bi);
    }

    let mut added_labels = 0usize;
    for (ai, l) in after.labels.iter().enumerate() {
        let matched = before_labels_map
            .get_mut(&label_key(l))
            .and_then(Vec::pop)
            .is_some();
        if !matched {
            label_status_after[ai] = Some(DiffStatus::Added);
            added_labels += 1;
            let bb = BBox {
                min: [l.at[0] - 3.0, l.at[1] - 2.0],
                max: [l.at[0] + 8.0, l.at[1] + 2.0],
                valid: true,
            };
            changed_bbox.include_bbox(bb);
            items.push(DiffChangeItem {
                category: "Label".to_owned(),
                label: l.text.clone(),
                detail: format!("Added {:?} label", l.kind),
                status: DiffStatus::Added,
                bbox: bb,
            });
        }
    }

    let mut removed_labels = 0usize;
    for remaining in before_labels_map.into_values() {
        for bi in remaining {
            label_status_before[bi] = Some(DiffStatus::Removed);
            removed_labels += 1;
            let l = &before.labels[bi];
            let bb = BBox {
                min: [l.at[0] - 3.0, l.at[1] - 2.0],
                max: [l.at[0] + 8.0, l.at[1] + 2.0],
                valid: true,
            };
            changed_bbox.include_bbox(bb);
            items.push(DiffChangeItem {
                category: "Label".to_owned(),
                label: l.text.clone(),
                detail: format!("Removed {:?} label", l.kind),
                status: DiffStatus::Removed,
                bbox: bb,
            });
        }
    }

    if added_wires > 0 {
        items.push(DiffChangeItem {
            category: "Wires".to_owned(),
            label: format!("+{added_wires} {}", plural(added_wires, "wire", "wires")),
            detail: "Added schematic connections".to_owned(),
            status: DiffStatus::Added,
            bbox: added_wire_bb,
        });
    }
    if removed_wires > 0 {
        items.push(DiffChangeItem {
            category: "Wires".to_owned(),
            label: format!("-{removed_wires} {}", plural(removed_wires, "wire", "wires")),
            detail: "Removed schematic connections".to_owned(),
            status: DiffStatus::Removed,
            bbox: removed_wire_bb,
        });
    }

    SchDiff {
        before,
        after,
        added_symbols,
        removed_symbols,
        modified_symbols,
        added_wires,
        removed_wires,
        added_labels,
        removed_labels,
        items,
        sym_status_after,
        sym_status_before,
        wire_status_after,
        wire_status_before,
        label_status_after,
        label_status_before,
        sym_move_vectors,
        changed_bbox,
        bounds,
    }
}

pub fn compute_kicad_diff(ext: &str, before_src: &str, after_src: &str) -> Result<KicadDiff, String> {
    let clean_ext = ext.trim().trim_start_matches('.').to_ascii_lowercase();
    let before_empty = before_src.trim().is_empty();
    let after_empty = after_src.trim().is_empty();

    match clean_ext.as_str() {
        "kicad_pcb" => {
            let before = if before_empty {
                PcbDoc::default()
            } else {
                parse_pcb::parse_pcb(before_src)?
            };
            let after = if after_empty {
                PcbDoc::default()
            } else {
                parse_pcb::parse_pcb(after_src)?
            };
            Ok(KicadDiff::Pcb(compute_pcb_diff(
                Arc::new(before),
                Arc::new(after),
            )))
        }
        "kicad_mod" => {
            let before = if before_empty {
                PcbDoc::default()
            } else {
                parse_pcb::parse_footprint(before_src)?
            };
            let after = if after_empty {
                PcbDoc::default()
            } else {
                parse_pcb::parse_footprint(after_src)?
            };
            Ok(KicadDiff::Pcb(compute_pcb_diff(
                Arc::new(before),
                Arc::new(after),
            )))
        }
        "kicad_sch" => {
            let before = if before_empty {
                SchematicDoc::default()
            } else {
                parse_sch::parse_schematic(before_src)?
            };
            let after = if after_empty {
                SchematicDoc::default()
            } else {
                parse_sch::parse_schematic(after_src)?
            };
            Ok(KicadDiff::Schematic(compute_sch_diff(
                Arc::new(before),
                Arc::new(after),
            )))
        }
        "kicad_sym" => {
            let before = if before_empty {
                SchematicDoc::default()
            } else {
                parse_sch::parse_symbol_lib(before_src)?
            };
            let after = if after_empty {
                SchematicDoc::default()
            } else {
                parse_sch::parse_symbol_lib(after_src)?
            };
            Ok(KicadDiff::Schematic(compute_sch_diff(
                Arc::new(before),
                Arc::new(after),
            )))
        }
        other => Err(format!("Unsupported KiCad diff extension: `{other}`")),
    }
}

// ---------------------------------------------------------------------------
// Painter 1: Ultra-Fast Vector Diff Thumbnail (<0.2 ms, 38x24px to 160x96px+)
// ---------------------------------------------------------------------------

pub fn paint_kicad_diff_thumbnail(
    painter: &egui::Painter,
    rect: Rect,
    diff: &KicadDiff,
    dark: bool,
) {
    if rect.width() < 4.0 || rect.height() < 4.0 {
        return;
    }
    let clipped = painter.with_clip_rect(rect);
    let pad = (rect.width().min(rect.height()) * 0.08).clamp(2.0, 8.0) as f64;
    let rounding = if rect.height() <= 32.0 {
        CornerRadius::same(3)
    } else {
        CornerRadius::same(5)
    };
    let thin = if rect.width() < 64.0 { 0.85_f32 } else { 1.15_f32 };
    let hi_w = if rect.width() < 64.0 { 1.35_f32 } else { 1.85_f32 };

    match diff {
        KicadDiff::Pcb(d) => {
            clipped.rect_filled(rect, rounding, palette::PCB_BG);
            let (xf, _) = ViewportXform::compute(d.bounds, rect, 1.0, Vec2::ZERO, false, pad);

            // Dim board substrate + Edge.Cuts outline
            let edge_bb = if d.after.edge_cuts_bbox.valid {
                d.after.edge_cuts_bbox
            } else {
                d.before.edge_cuts_bbox
            };
            if edge_bb.valid {
                let sr = xf.rect_to_screen(edge_bb);
                clipped.rect_filled(sr, CornerRadius::same(1), palette::PCB_SUBSTRATE);
            }

            let dim_edge = scale_alpha(palette::pcb_layer_style("Edge.Cuts").color, 0.34);
            for g in &d.after.graphics {
                if is_edge_graphic(g) {
                    paint_pcb_graphic(&clipped, &xf, g, dim_edge, 0.75);
                }
            }

            // Dim unchanged copper tracks (strided when huge so thumbnail stays <0.2ms)
            let stride = (d.after.tracks.len() / THUMB_UNCHANGED_MAX).max(1);
            for (idx, tr) in d.after.tracks.iter().enumerate() {
                if d.track_status_after.get(idx).copied().flatten().is_some() {
                    continue;
                }
                if idx % stride != 0 {
                    continue;
                }
                let col = scale_alpha(palette::pcb_layer_style(&tr.layer).color, 0.24);
                paint_pcb_track(&clipped, &xf, tr, col, 0.65);
            }

            // Dim unchanged footprints
            let fp_stride = (d.after.footprints.len() / 400).max(1);
            let dim_fp = Color32::from_rgba_unmultiplied(186, 204, 218, 52);
            for (idx, fp) in d.after.footprints.iter().enumerate() {
                if d.fp_status_after.get(idx).copied().flatten().is_some() || idx % fp_stride != 0 {
                    continue;
                }
                if fp.bbox.valid {
                    let sr = xf.rect_to_screen(fp.bbox);
                    clipped.rect_stroke(
                        sr,
                        CornerRadius::ZERO,
                        Stroke::new(0.6_f32, dim_fp),
                        StrokeKind::Middle,
                    );
                }
            }

            // Removed tracks / vias / footprints in bright coral
            for (idx, tr) in d.before.tracks.iter().enumerate() {
                if d.track_status_before.get(idx).copied().flatten() == Some(DiffStatus::Removed) {
                    paint_pcb_track(&clipped, &xf, tr, palette::DIFF_REMOVED, hi_w);
                }
            }
            for (idx, v) in d.before.vias.iter().enumerate() {
                if d.via_status_before.get(idx).copied().flatten() == Some(DiffStatus::Removed) {
                    clipped.circle_filled(xf.to_screen(v.at), hi_w.max(1.6), palette::DIFF_REMOVED);
                }
            }
            for (idx, fp) in d.before.footprints.iter().enumerate() {
                if d.fp_status_before.get(idx).copied().flatten() == Some(DiffStatus::Removed) {
                    paint_thumb_box(&clipped, &xf, footprint_bbox(fp), palette::DIFF_REMOVED, hi_w);
                }
            }

            // Added tracks / vias / footprints in bright emerald green
            for (idx, tr) in d.after.tracks.iter().enumerate() {
                if d.track_status_after.get(idx).copied().flatten() == Some(DiffStatus::Added) {
                    paint_pcb_track(&clipped, &xf, tr, palette::DIFF_ADDED, hi_w);
                }
            }
            for (idx, v) in d.after.vias.iter().enumerate() {
                if d.via_status_after.get(idx).copied().flatten() == Some(DiffStatus::Added) {
                    clipped.circle_filled(xf.to_screen(v.at), hi_w.max(1.6), palette::DIFF_ADDED);
                }
            }
            for (idx, fp) in d.after.footprints.iter().enumerate() {
                match d.fp_status_after.get(idx).copied().flatten() {
                    Some(DiffStatus::Added) => {
                        paint_thumb_box(&clipped, &xf, footprint_bbox(fp), palette::DIFF_ADDED, hi_w);
                    }
                    Some(DiffStatus::Modified) => {
                        paint_thumb_box(&clipped, &xf, footprint_bbox(fp), palette::DIFF_MODIFIED, hi_w);
                    }
                    _ => {}
                }
            }

            // Highlight ring around changed_bbox
            paint_changed_bbox_ring(&clipped, &xf, d.changed_bbox, thin);
        }
        KicadDiff::Schematic(d) => {
            let pal = SchPalette::for_theme(dark);
            clipped.rect_filled(rect, rounding, pal.bg);
            let (xf, _) = ViewportXform::compute(d.bounds, rect, 1.0, Vec2::ZERO, false, pad);

            // Dim unchanged wires
            let w_stride = (d.after.wires.len() / THUMB_UNCHANGED_MAX).max(1);
            let dim_wire = scale_alpha(pal.wire, 0.24);
            for (idx, w) in d.after.wires.iter().enumerate() {
                if d.wire_status_after.get(idx).copied().flatten().is_some() || idx % w_stride != 0 {
                    continue;
                }
                if w.pts.len() >= 2 {
                    let pts: Vec<Pos2> = w.pts.iter().map(|p| xf.to_screen(*p)).collect();
                    clipped.add(Shape::line(pts, Stroke::new(0.65_f32, dim_wire)));
                }
            }

            // Dim unchanged symbols
            let s_stride = (d.after.symbols.len() / 400).max(1);
            let dim_sym = scale_alpha(pal.symbol_stroke, 0.24);
            for (idx, sym) in d.after.symbols.iter().enumerate() {
                if d.sym_status_after.get(idx).copied().flatten().is_some() || idx % s_stride != 0 {
                    continue;
                }
                if sym.bbox.valid {
                    let sr = xf.rect_to_screen(sym.bbox);
                    clipped.rect_stroke(
                        sr,
                        CornerRadius::ZERO,
                        Stroke::new(0.7_f32, dim_sym),
                        StrokeKind::Middle,
                    );
                }
            }

            // Removed wires / symbols / labels (coral)
            for (idx, w) in d.before.wires.iter().enumerate() {
                if d.wire_status_before.get(idx).copied().flatten() == Some(DiffStatus::Removed)
                    && w.pts.len() >= 2
                {
                    let pts: Vec<Pos2> = w.pts.iter().map(|p| xf.to_screen(*p)).collect();
                    clipped.add(Shape::line(pts, Stroke::new(hi_w, palette::DIFF_REMOVED)));
                }
            }
            for (idx, sym) in d.before.symbols.iter().enumerate() {
                if d.sym_status_before.get(idx).copied().flatten() == Some(DiffStatus::Removed) {
                    paint_thumb_box(&clipped, &xf, symbol_bbox(sym), palette::DIFF_REMOVED, hi_w);
                }
            }
            for (idx, lbl) in d.before.labels.iter().enumerate() {
                if d.label_status_before.get(idx).copied().flatten() == Some(DiffStatus::Removed) {
                    clipped.circle_filled(xf.to_screen(lbl.at), hi_w.max(1.6), palette::DIFF_REMOVED);
                }
            }

            // Added / modified wires, symbols, labels (emerald / amber)
            for (idx, w) in d.after.wires.iter().enumerate() {
                if d.wire_status_after.get(idx).copied().flatten() == Some(DiffStatus::Added)
                    && w.pts.len() >= 2
                {
                    let pts: Vec<Pos2> = w.pts.iter().map(|p| xf.to_screen(*p)).collect();
                    clipped.add(Shape::line(pts, Stroke::new(hi_w, palette::DIFF_ADDED)));
                }
            }
            for (idx, sym) in d.after.symbols.iter().enumerate() {
                match d.sym_status_after.get(idx).copied().flatten() {
                    Some(DiffStatus::Added) => {
                        paint_thumb_box(&clipped, &xf, symbol_bbox(sym), palette::DIFF_ADDED, hi_w);
                    }
                    Some(DiffStatus::Modified) => {
                        paint_thumb_box(&clipped, &xf, symbol_bbox(sym), palette::DIFF_MODIFIED, hi_w);
                    }
                    _ => {}
                }
            }
            for (idx, lbl) in d.after.labels.iter().enumerate() {
                if d.label_status_after.get(idx).copied().flatten() == Some(DiffStatus::Added) {
                    clipped.circle_filled(xf.to_screen(lbl.at), hi_w.max(1.6), palette::DIFF_ADDED);
                }
            }

            paint_changed_bbox_ring(&clipped, &xf, d.changed_bbox, thin);
        }
    }
}

// ---------------------------------------------------------------------------
// Painter 2: Full Interactive Visual Diff Canvas (Overlay | Wipe | Blink)
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub struct KicadDiffViewState {
    pub mode: DiffOverlayMode,
    pub wipe_ratio: f32,
    pub blink_period_secs: f64,
    pub blink_paused: bool,
    pub blink_show_after: bool,
    pub fit_mode: bool,
    pub zoom: f32,
    pub pan: Vec2,
    pub pending_focus_bbox: Option<BBox>,
    pub selected_item: Option<usize>,
    dragging_wipe: bool,
    prev_hud_rects: Vec<Rect>,
}

impl Default for KicadDiffViewState {
    fn default() -> Self {
        Self::new()
    }
}

impl KicadDiffViewState {
    pub fn new() -> Self {
        Self {
            mode: DiffOverlayMode::Composite,
            wipe_ratio: 0.5,
            blink_period_secs: 0.85,
            blink_paused: false,
            blink_show_after: true,
            fit_mode: true,
            zoom: 1.0,
            pan: Vec2::ZERO,
            pending_focus_bbox: None,
            selected_item: None,
            dragging_wipe: false,
            prev_hud_rects: Vec::new(),
        }
    }

    pub fn reset(&mut self) {
        self.fit_mode = true;
        self.zoom = 1.0;
        self.pan = Vec2::ZERO;
        self.pending_focus_bbox = None;
    }

    pub fn zoom_to_changes(&mut self, diff: &KicadDiff) {
        let cb = diff.changed_bbox();
        if cb.valid {
            self.pending_focus_bbox = Some(cb.expand(cb.width().max(cb.height()).max(4.0) * 0.14));
        } else {
            self.reset();
        }
    }

    fn apply_focus_bbox(&mut self, target: BBox, bounds: BBox, rect: Rect) {
        if !target.valid {
            return;
        }
        let (_, fit_scale) = ViewportXform::compute(bounds, rect, 1.0, Vec2::ZERO, false, 24.0);
        let tw = target.width().max(3.0);
        let th = target.height().max(3.0);
        let desired_scale = ((rect.width() as f64 * 0.68) / tw)
            .min((rect.height() as f64 * 0.64) / th);
        let next_zoom = (desired_scale / fit_scale.max(1e-4))
            .clamp(MIN_ZOOM as f64, MAX_ZOOM as f64) as f32;
        self.fit_mode = false;
        self.zoom = next_zoom;
        let actual_scale = fit_scale * (self.zoom as f64);
        let wc = bounds.center();
        let tc = target.center();
        self.pan = Vec2::new(
            -((tc[0] - wc[0]) * actual_scale) as f32,
            -((tc[1] - wc[1]) * actual_scale) as f32,
        );
    }
}

pub fn paint_kicad_diff_interactive(
    ui: &mut Ui,
    diff: &KicadDiff,
    state: &mut KicadDiffViewState,
    height: f32,
) {
    let dark = ui.visuals().dark_mode;
    let p = theme::palette(ui);
    let is_pcb = matches!(diff, KicadDiff::Pcb(_));
    let on_dark = is_pcb || dark;

    let alloc_w = ui.available_width().max(120.0);
    let alloc_h = height.max(120.0);
    let (rect, mut response) =
        ui.allocate_exact_size(Vec2::new(alloc_w, alloc_h), Sense::click_and_drag());

    let bounds = diff.bounds();
    if let Some(target) = state.pending_focus_bbox.take() {
        state.apply_focus_bbox(target, bounds, rect);
    }

    let pointer_pos = ui.input(|i| i.pointer.hover_pos());
    let press_origin = ui.input(|i| i.pointer.press_origin());
    let interact_pos = response.interact_pointer_pos();
    let popup_open = egui::Popup::is_any_open(ui.ctx());
    let in_hud = |pos: Pos2| state.prev_hud_rects.iter().any(|r| r.contains(pos));
    let pointer_in_hud = popup_open || pointer_pos.is_some_and(in_hud);
    let press_in_hud =
        popup_open || press_origin.is_some_and(in_hud) || interact_pos.is_some_and(in_hud);

    // Wipe split handle drag vs canvas pan
    let split_x = rect.left() + rect.width() * state.wipe_ratio.clamp(0.05, 0.95);
    let near_wipe = state.mode == DiffOverlayMode::Wipe
        && !pointer_in_hud
        && pointer_pos.is_some_and(|pos| rect.contains(pos) && (pos.x - split_x).abs() <= 9.0);

    if near_wipe {
        response = response.on_hover_cursor(CursorIcon::ResizeHorizontal);
    }
    if response.drag_started() && near_wipe {
        state.dragging_wipe = true;
    }
    if response.drag_stopped() {
        state.dragging_wipe = false;
    }

    if state.dragging_wipe {
        if let Some(pos) = response.interact_pointer_pos().or(pointer_pos) {
            state.wipe_ratio = ((pos.x - rect.left()) / rect.width().max(1.0)).clamp(0.05, 0.95);
        }
        response = response.on_hover_cursor(CursorIcon::ResizeHorizontal);
    } else if response.dragged() && !press_in_hud {
        state.fit_mode = false;
        state.pan += ui.input(|i| i.pointer.delta());
        response = response.on_hover_cursor(CursorIcon::Grabbing);
    }

    // Pointer-anchored zoom
    if response.hovered() && !pointer_in_hud {
        let (zoom_delta, scroll_y) = ui.input(|i| (i.zoom_delta(), i.smooth_scroll_delta.y));
        let factor = if (zoom_delta - 1.0_f32).abs() > 1e-4_f32 {
            zoom_delta
        } else if scroll_y.abs() > 0.01_f32 {
            (scroll_y * 0.0028_f32).exp()
        } else {
            1.0_f32
        };
        if (factor - 1.0_f32).abs() > 1e-4_f32 {
            let prev = state.zoom;
            let next = (prev * factor).clamp(MIN_ZOOM, MAX_ZOOM);
            if let Some(cursor) = response.hover_pos() {
                let anchor = cursor - rect.center();
                let ratio = next / prev.max(1e-4_f32);
                state.pan = anchor * (1.0_f32 - ratio) + state.pan * ratio;
            }
            state.fit_mode = false;
            state.zoom = next;
        }
    }

    if response.double_clicked() && !press_in_hud {
        state.reset();
    }

    let (mut xf, _) = ViewportXform::compute(
        bounds,
        rect,
        if state.fit_mode { 1.0 } else { state.zoom },
        if state.fit_mode { Vec2::ZERO } else { state.pan },
        false,
        24.0,
    );
    if !state.fit_mode {
        let max_px = ((bounds.width() * xf.scale) as f32 * 0.72 + rect.width() * 0.42).max(100.0);
        let max_py =
            ((bounds.height() * xf.scale) as f32 * 0.72 + rect.height() * 0.42).max(100.0);
        let clamped = Vec2::new(
            state.pan.x.clamp(-max_px, max_px),
            state.pan.y.clamp(-max_py, max_py),
        );
        if clamped != state.pan {
            state.pan = clamped;
            let (recomputed, _) =
                ViewportXform::compute(bounds, rect, state.zoom, state.pan, false, 24.0);
            xf = recomputed;
        }
    }

    // Determine Blink phase
    let blink_after = if state.mode == DiffOverlayMode::Blink {
        if state.blink_paused {
            state.blink_show_after
        } else {
            let t = ui.ctx().input(|i| i.time);
            let period = state.blink_period_secs.max(0.25);
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(60));
            ((t / period).floor() as i64).rem_euclid(2) == 1
        }
    } else {
        true
    };

    // Paint diff viewport according to active overlay mode
    let painter = ui.painter().with_clip_rect(rect);
    let bg = if is_pcb {
        palette::PCB_BG
    } else {
        SchPalette::for_theme(dark).bg
    };
    painter.rect_filled(rect, CornerRadius::same(6), bg);

    match state.mode {
        DiffOverlayMode::Composite => match diff {
            KicadDiff::Pcb(d) => paint_pcb_composite(&painter, &xf, d),
            KicadDiff::Schematic(d) => paint_sch_composite(&painter, &xf, d, dark),
        },
        DiffOverlayMode::Wipe => {
            let cur_split_x = rect.left() + rect.width() * state.wipe_ratio.clamp(0.05, 0.95);
            let left_rect = Rect::from_min_max(rect.min, Pos2::new(cur_split_x, rect.bottom()));
            let right_rect = Rect::from_min_max(Pos2::new(cur_split_x, rect.top()), rect.max);

            let left_p = painter.with_clip_rect(left_rect);
            let right_p = painter.with_clip_rect(right_rect);
            match diff {
                KicadDiff::Pcb(d) => {
                    paint_pcb_single_side(&left_p, &xf, &d.before, &d.track_status_before, &d.via_status_before, &d.fp_status_before);
                    paint_pcb_single_side(&right_p, &xf, &d.after, &d.track_status_after, &d.via_status_after, &d.fp_status_after);
                }
                KicadDiff::Schematic(d) => {
                    paint_sch_single_side(&left_p, &xf, &d.before, &d.sym_status_before, &d.wire_status_before, &d.label_status_before, dark);
                    paint_sch_single_side(&right_p, &xf, &d.after, &d.sym_status_after, &d.wire_status_after, &d.label_status_after, dark);
                }
            }

            // Crisp vertical wipe rail + drag grip
            let rail_col = if on_dark {
                Color32::from_rgb(232, 240, 248)
            } else {
                p.accent
            };
            painter.line_segment(
                [Pos2::new(cur_split_x, rect.top()), Pos2::new(cur_split_x, rect.bottom())],
                Stroke::new(1.5_f32, rail_col),
            );
            let handle = Rect::from_center_size(
                Pos2::new(cur_split_x, rect.center().y),
                Vec2::new(16.0, 28.0),
            );
            painter.rect(
                handle,
                CornerRadius::same(8),
                if on_dark {
                    Color32::from_rgba_unmultiplied(20, 28, 34, 235)
                } else {
                    Color32::from_rgba_unmultiplied(252, 250, 244, 240)
                },
                Stroke::new(1.1_f32, rail_col),
                StrokeKind::Inside,
            );
            painter.text(
                handle.center(),
                egui::Align2::CENTER_CENTER,
                "⇄",
                FontId::proportional(11.0_f32),
                rail_col,
            );

            // Compact BEFORE / AFTER side pills
            paint_side_pill(
                &painter,
                Pos2::new(rect.left() + HUD_INSET, rect.bottom() - HUD_INSET - 20.0),
                "BEFORE",
                palette::DIFF_REMOVED,
                on_dark,
            );
            paint_side_pill_right(
                &painter,
                Pos2::new(rect.right() - HUD_INSET, rect.bottom() - HUD_INSET - 20.0),
                "AFTER",
                palette::DIFF_ADDED,
                on_dark,
            );
        }
        DiffOverlayMode::Blink => {
            match diff {
                KicadDiff::Pcb(d) => {
                    if blink_after {
                        paint_pcb_single_side(&painter, &xf, &d.after, &d.track_status_after, &d.via_status_after, &d.fp_status_after);
                    } else {
                        paint_pcb_single_side(&painter, &xf, &d.before, &d.track_status_before, &d.via_status_before, &d.fp_status_before);
                    }
                }
                KicadDiff::Schematic(d) => {
                    if blink_after {
                        paint_sch_single_side(&painter, &xf, &d.after, &d.sym_status_after, &d.wire_status_after, &d.label_status_after, dark);
                    } else {
                        paint_sch_single_side(&painter, &xf, &d.before, &d.sym_status_before, &d.wire_status_before, &d.label_status_before, dark);
                    }
                }
            }
            paint_side_pill(
                &painter,
                Pos2::new(rect.left() + HUD_INSET, rect.bottom() - HUD_INSET - 20.0),
                if blink_after { "AFTER (B)" } else { "BEFORE (A)" },
                if blink_after {
                    palette::DIFF_ADDED
                } else {
                    palette::DIFF_REMOVED
                },
                on_dark,
            );
        }
    }

    // Highlight selected DiffChangeItem bbox if any
    if let Some(sel_idx) = state.selected_item {
        if let Some(item) = diff.items().get(sel_idx) {
            if item.bbox.valid {
                let sr = xf.rect_to_screen(item.bbox).expand(5.0);
                let col = item.status.color();
                painter.rect_filled(sr, CornerRadius::same(5), with_alpha(col, 32));
                painter.rect_stroke(
                    sr,
                    CornerRadius::same(5),
                    Stroke::new(2.0_f32, col),
                    StrokeKind::Outside,
                );
            }
        }
    }

    // Outer frame stroke
    painter.rect_stroke(
        rect,
        CornerRadius::same(6),
        Stroke::new(1.0_f32, p.border),
        StrokeKind::Inside,
    );

    // Floating translucent HUD overlays inside the diff viewport
    let hud_bg = if on_dark {
        Color32::from_rgba_unmultiplied(18, 25, 31, 226)
    } else {
        Color32::from_rgba_unmultiplied(252, 250, 244, 234)
    };
    let hud_border = if on_dark {
        Color32::from_rgba_unmultiplied(84, 108, 124, 160)
    } else {
        Color32::from_rgba_unmultiplied(166, 158, 144, 185)
    };
    let hud_text = if on_dark {
        Color32::from_rgb(232, 240, 246)
    } else {
        Color32::from_rgb(30, 34, 38)
    };
    let hud_muted = if on_dark {
        Color32::from_rgb(148, 170, 184)
    } else {
        Color32::from_rgb(94, 98, 96)
    };

    let mut next_hud_rects = Vec::with_capacity(4);

    // Top-left floating mode switcher + Zoom to changes + Fit
    let tl_max = Rect::from_min_max(
        Pos2::new(rect.left() + HUD_INSET, rect.top() + HUD_INSET),
        Pos2::new(
            (rect.right() - HUD_INSET).max(rect.left() + 140.0),
            (rect.top() + HUD_INSET + 32.0).min(rect.bottom()),
        ),
    );
    let tl_resp = ui.scope_builder(
        UiBuilder::new()
            .id_salt((rect.min.x.to_bits(), rect.min.y.to_bits(), "kicad-diff-tl"))
            .max_rect(tl_max)
            .layout(egui::Layout::left_to_right(Align::Center)),
        |ui| {
            egui::Frame::new()
                .fill(hud_bg)
                .stroke(Stroke::new(0.9_f32, hud_border))
                .corner_radius(CornerRadius::same(6))
                .inner_margin(Margin::symmetric(6, 3))
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    for (lbl, mode) in [
                        ("Overlay", DiffOverlayMode::Composite),
                        ("Wipe", DiffOverlayMode::Wipe),
                        ("Blink", DiffOverlayMode::Blink),
                    ] {
                        let active = state.mode == mode;
                        let col = if active {
                            if on_dark {
                                Color32::from_rgb(245, 196, 108)
                            } else {
                                p.accent
                            }
                        } else {
                            hud_muted
                        };
                        if diff_hud_btn(ui, lbl, col, active).clicked() {
                            state.mode = mode;
                        }
                    }

                    if state.mode == DiffOverlayMode::Blink {
                        let pause_lbl = if state.blink_paused { "▶" } else { "⏸" };
                        if diff_hud_btn(ui, pause_lbl, hud_text, false)
                            .on_hover_text(if state.blink_paused {
                                "Resume A↔B blink"
                            } else {
                                "Pause A↔B blink"
                            })
                            .clicked()
                        {
                            state.blink_paused = !state.blink_paused;
                        }
                        if state.blink_paused
                            && diff_hud_btn(ui, "A↔B", hud_text, false)
                                .on_hover_text("Toggle Before / After")
                                .clicked()
                        {
                            state.blink_show_after = !state.blink_show_after;
                        }
                    }

                    ui.label(RichText::new("·").size(11.0).color(scale_alpha(hud_muted, 0.6)));

                    if diff.changed_bbox().valid
                        && diff_hud_btn(ui, "Zoom to changes", palette::DIFF_ADDED, false)
                            .on_hover_text("Frame all added, removed, and moved elements")
                            .clicked()
                    {
                        state.zoom_to_changes(diff);
                    }
                    if diff_hud_btn(ui, "Fit", hud_text, state.fit_mode)
                        .on_hover_text("Reset zoom to fit full board/sheet")
                        .clicked()
                    {
                        state.reset();
                    }
                })
                .response
                .rect
        },
    );
    next_hud_rects.push(tl_resp.inner);

    // Top-right concise summary chips (+N -M ~K), measured pixel-tight
    let chips = diff.summary_chips();
    if !chips.is_empty() && rect.width() >= 360.0 {
        let galleys: Vec<(std::sync::Arc<egui::Galley>, Color32)> = chips
            .iter()
            .map(|(txt, col)| {
                (
                    painter.layout_no_wrap(txt.clone(), FontId::monospace(11.0_f32), *col),
                    *col,
                )
            })
            .collect();
        let gap = 7.0_f32;
        let pad_x = 8.0_f32;
        let content_w: f32 = galleys.iter().map(|(g, _)| g.size().x).sum::<f32>()
            + gap * (galleys.len().saturating_sub(1) as f32);
        let pill_w = content_w + pad_x * 2.0;
        let pill_h = 22.0_f32;
        let tr_rect = Rect::from_min_size(
            Pos2::new(rect.right() - HUD_INSET - pill_w, rect.top() + HUD_INSET),
            Vec2::new(pill_w, pill_h),
        );
        painter.rect(
            tr_rect,
            CornerRadius::same(6),
            hud_bg,
            Stroke::new(0.9_f32, hud_border),
            StrokeKind::Inside,
        );
        let mut cursor_x = tr_rect.left() + pad_x;
        for (g, col) in galleys {
            let w = g.size().x;
            let h = g.size().y;
            painter.galley(
                Pos2::new(cursor_x, tr_rect.center().y - h * 0.5),
                g,
                col,
            );
            cursor_x += w + gap;
        }
        next_hud_rects.push(tr_rect);
    }

    // Bottom clickable change chips strip (when Composite mode or space permits)
    let items = diff.items();
    if !items.is_empty() && rect.height() >= 180.0 && rect.width() >= 280.0 {
        let side_reserve = if state.mode == DiffOverlayMode::Composite {
            HUD_INSET
        } else {
            86.0
        };
        let strip_left = rect.left() + side_reserve;
        let strip_right = (rect.right() - side_reserve).max(strip_left + 100.0);
        let strip_rect = Rect::from_min_max(
            Pos2::new(strip_left, rect.bottom() - HUD_INSET - 26.0),
            Pos2::new(strip_right, rect.bottom() - HUD_INSET),
        );
        let strip_resp = ui.scope_builder(
            UiBuilder::new()
                .id_salt((rect.min.x.to_bits(), rect.min.y.to_bits(), "kicad-diff-chips"))
                .max_rect(strip_rect)
                .layout(egui::Layout::left_to_right(Align::Center)),
            |ui| {
                egui::ScrollArea::horizontal()
                    .id_salt((rect.min.x.to_bits(), rect.min.y.to_bits(), "kicad-diff-chip-scroll"))
                    .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.x = 5.0;
                        for (idx, item) in items.iter().take(18).enumerate() {
                            let col = item.status.color();
                            let selected = state.selected_item == Some(idx);
                            let chip_txt = format!("{} {}", item.status.symbol(), item.label);
                            let btn = ui
                                .add(
                                    egui::Button::new(
                                        RichText::new(chip_txt)
                                            .monospace()
                                            .size(10.5_f32)
                                            .color(col),
                                    )
                                    .fill(if selected {
                                        with_alpha(col, 44)
                                    } else {
                                        hud_bg
                                    })
                                    .stroke(Stroke::new(
                                        if selected { 1.25_f32 } else { 0.85_f32 },
                                        if selected { col } else { hud_border },
                                    ))
                                    .corner_radius(CornerRadius::same(11))
                                    .min_size(Vec2::new(0.0, 22.0)),
                                )
                                .on_hover_text(format!("{}: {}", item.category, item.detail));
                            if btn.clicked() {
                                state.selected_item = Some(idx);
                                if item.bbox.valid {
                                    state.pending_focus_bbox = Some(item.bbox.expand(2.5));
                                }
                            }
                        }
                    });
                strip_rect
            },
        );
        next_hud_rects.push(strip_resp.inner);
    }

    // Subtle scale bar readout in bottom-right corner when Composite mode
    if state.mode == DiffOverlayMode::Composite && items.is_empty() {
        if let Some((step_mm, bar_px)) = nice_scale_bar_mm(xf.scale) {
            let lbl = canvas::format_scale_mm(step_mm);
            let g = painter.layout_no_wrap(lbl, FontId::monospace(9.5_f32), hud_muted);
            let bx = rect.right() - HUD_INSET - bar_px.max(g.size().x) - 10.0;
            let by = rect.bottom() - HUD_INSET - 22.0;
            painter.galley(Pos2::new(bx, by), g, hud_muted);
            painter.line_segment(
                [Pos2::new(bx, by + 14.0), Pos2::new(bx + bar_px, by + 14.0)],
                Stroke::new(1.5_f32, hud_muted),
            );
        }
    }

    state.prev_hud_rects = next_hud_rects;
}

// ---------------------------------------------------------------------------
// Diff Scene Painters (Composite, Single-Side for Wipe/Blink)
// ---------------------------------------------------------------------------

fn paint_pcb_composite(painter: &egui::Painter, xf: &ViewportXform, d: &PcbDiff) {
    let dim = palette::DIFF_UNCHANGED_ALPHA;

    // Board substrate
    let edge_bb = if d.after.edge_cuts_bbox.valid {
        d.after.edge_cuts_bbox
    } else {
        d.before.edge_cuts_bbox
    };
    if edge_bb.valid {
        painter.rect_filled(xf.rect_to_screen(edge_bb), CornerRadius::same(2), palette::PCB_SUBSTRATE);
    }

    // Dim unchanged zones
    for z in &d.after.zones {
        let base = palette::pcb_layer_style(&z.layer).color;
        paint_zone_fill(painter, xf, z, with_alpha(base, 26), with_alpha(base, 48));
    }

    // Dim unchanged tracks
    for (idx, tr) in d.after.tracks.iter().enumerate() {
        if d.track_status_after.get(idx).copied().flatten().is_some() {
            continue;
        }
        let col = scale_alpha(palette::pcb_layer_style(&tr.layer).color, dim);
        paint_pcb_track(painter, xf, tr, col, 1.0);
    }

    // Dim unchanged footprints & pads
    for (idx, fp) in d.after.footprints.iter().enumerate() {
        if d.fp_status_after.get(idx).copied().flatten().is_some() {
            continue;
        }
        if fp.bbox.valid && !fp.bbox.expand(2.0).intersects(xf.visible_world) {
            continue;
        }
        for pad in &fp.pads {
            let c = scale_alpha(pad_layer_color(pad, &fp.layer), dim);
            paint_pcb_pad(painter, xf, pad, c, palette::PCB_BG, None);
        }
        let silk = scale_alpha(palette::pcb_layer_style("F.SilkS").color, dim * 0.75);
        for g in &fp.graphics {
            if is_silk_graphic(g) {
                paint_pcb_graphic(painter, xf, g, silk, 0.75);
            }
        }
    }

    // Dim unchanged vias
    let dim_via = scale_alpha(Color32::from_rgb(206, 214, 222), dim);
    for (idx, v) in d.after.vias.iter().enumerate() {
        if d.via_status_after.get(idx).copied().flatten().is_some() {
            continue;
        }
        paint_pcb_via(painter, xf, v, dim_via, palette::PCB_BG, 1.2);
    }

    // Board outline
    let edge_col = scale_alpha(palette::pcb_layer_style("Edge.Cuts").color, 0.55);
    for g in &d.after.graphics {
        if is_edge_graphic(g) {
            paint_pcb_graphic(painter, xf, g, edge_col, 1.3);
        }
    }

    // REMOVED tracks, vias, footprints (coral)
    for (idx, tr) in d.before.tracks.iter().enumerate() {
        if d.track_status_before.get(idx).copied().flatten() == Some(DiffStatus::Removed) {
            paint_pcb_track(painter, xf, tr, palette::DIFF_REMOVED, 2.0);
        }
    }
    for (idx, v) in d.before.vias.iter().enumerate() {
        if d.via_status_before.get(idx).copied().flatten() == Some(DiffStatus::Removed) {
            paint_pcb_via(painter, xf, v, palette::DIFF_REMOVED, palette::PCB_BG, 2.2);
        }
    }
    for (idx, fp) in d.before.footprints.iter().enumerate() {
        match d.fp_status_before.get(idx).copied().flatten() {
            Some(DiffStatus::Removed) => {
                paint_diff_footprint(painter, xf, fp, palette::DIFF_REMOVED, true);
            }
            Some(DiffStatus::Modified) => {
                paint_diff_footprint(
                    painter,
                    xf,
                    fp,
                    scale_alpha(palette::DIFF_MODIFIED, 0.45),
                    true,
                );
            }
            _ => {}
        }
    }

    // ADDED & MODIFIED tracks, vias, footprints (emerald / amber)
    for (idx, tr) in d.after.tracks.iter().enumerate() {
        if d.track_status_after.get(idx).copied().flatten() == Some(DiffStatus::Added) {
            paint_pcb_track(painter, xf, tr, palette::DIFF_ADDED, 2.0);
        }
    }
    for (idx, v) in d.after.vias.iter().enumerate() {
        if d.via_status_after.get(idx).copied().flatten() == Some(DiffStatus::Added) {
            paint_pcb_via(painter, xf, v, palette::DIFF_ADDED, palette::PCB_BG, 2.2);
        }
    }
    for (idx, fp) in d.after.footprints.iter().enumerate() {
        match d.fp_status_after.get(idx).copied().flatten() {
            Some(DiffStatus::Added) => {
                paint_diff_footprint(painter, xf, fp, palette::DIFF_ADDED, false);
            }
            Some(DiffStatus::Modified) => {
                paint_diff_footprint(painter, xf, fp, palette::DIFF_MODIFIED, false);
            }
            _ => {}
        }
    }

    // Displacement vectors for moved footprints
    for (from, to, lbl) in &d.fp_move_vectors {
        paint_move_arrow(painter, xf, *from, *to, lbl, palette::DIFF_MODIFIED);
    }
}

fn paint_pcb_single_side(
    painter: &egui::Painter,
    xf: &ViewportXform,
    pcb: &PcbDoc,
    track_status: &[Option<DiffStatus>],
    via_status: &[Option<DiffStatus>],
    fp_status: &[Option<DiffStatus>],
) {
    if pcb.edge_cuts_bbox.valid {
        painter.rect_filled(
            xf.rect_to_screen(pcb.edge_cuts_bbox),
            CornerRadius::same(2),
            palette::PCB_SUBSTRATE,
        );
    }
    for z in &pcb.zones {
        let base = palette::pcb_layer_style(&z.layer).color;
        paint_zone_fill(painter, xf, z, with_alpha(base, 54), with_alpha(base, 92));
    }
    for (idx, tr) in pcb.tracks.iter().enumerate() {
        let st = track_status.get(idx).copied().flatten();
        let col = match st {
            Some(s) => s.color(),
            None => palette::pcb_layer_style(&tr.layer).color,
        };
        paint_pcb_track(painter, xf, tr, col, if st.is_some() { 1.8 } else { 1.15 });
    }
    for (idx, fp) in pcb.footprints.iter().enumerate() {
        if fp.bbox.valid && !fp.bbox.expand(2.0).intersects(xf.visible_world) {
            continue;
        }
        let st = fp_status.get(idx).copied().flatten();
        for pad in &fp.pads {
            let col = match st {
                Some(s) => s.color(),
                None => pad_layer_color(pad, &fp.layer),
            };
            paint_pcb_pad(painter, xf, pad, col, palette::PCB_BG, None);
        }
        if let Some(s) = st {
            if fp.bbox.valid {
                painter.rect_stroke(
                    xf.rect_to_screen(fp.bbox).expand(2.0),
                    CornerRadius::same(2),
                    Stroke::new(1.4_f32, s.color()),
                    StrokeKind::Outside,
                );
            }
        }
    }
    let via_base = Color32::from_rgb(206, 214, 222);
    for (idx, v) in pcb.vias.iter().enumerate() {
        let st = via_status.get(idx).copied().flatten();
        let col = st.map(DiffStatus::color).unwrap_or(via_base);
        paint_pcb_via(painter, xf, v, col, palette::PCB_BG, if st.is_some() { 2.0 } else { 1.4 });
    }
    let edge_col = palette::pcb_layer_style("Edge.Cuts").color;
    for g in &pcb.graphics {
        if is_edge_graphic(g) {
            paint_pcb_graphic(painter, xf, g, edge_col, 1.5);
        }
    }
}

fn paint_sch_composite(painter: &egui::Painter, xf: &ViewportXform, d: &SchDiff, dark: bool) {
    let pal = SchPalette::for_theme(dark);
    let dim = palette::DIFF_UNCHANGED_ALPHA;

    // Dim paper frame
    if let Some([pw, ph]) = d.after.paper_size.or(d.before.paper_size) {
        let outer = xf.rect_to_screen(BBox {
            min: [0.0, 0.0],
            max: [pw, ph],
            valid: true,
        });
        painter.rect_stroke(
            outer,
            CornerRadius::ZERO,
            Stroke::new(1.0_f32, scale_alpha(pal.paper_border, 0.45)),
            StrokeKind::Inside,
        );
    }

    // Dim unchanged symbols
    for (idx, sym) in d.after.symbols.iter().enumerate() {
        if d.sym_status_after.get(idx).copied().flatten().is_some() {
            continue;
        }
        if sym.bbox.valid && !sym.bbox.expand(4.0).intersects(xf.visible_world) {
            continue;
        }
        paint_diff_symbol(
            painter,
            xf,
            sym,
            scale_alpha(pal.symbol_stroke, dim),
            scale_alpha(pal.symbol_fill, dim),
            scale_alpha(pal.pin, dim),
            false,
        );
    }

    // Dim unchanged wires & labels
    for (idx, w) in d.after.wires.iter().enumerate() {
        if d.wire_status_after.get(idx).copied().flatten().is_some() || w.pts.len() < 2 {
            continue;
        }
        if w.bbox.valid && !w.bbox.expand(1.0).intersects(xf.visible_world) {
            continue;
        }
        let col = scale_alpha(if w.is_bus { pal.bus } else { pal.wire }, dim);
        let pts: Vec<Pos2> = w.pts.iter().map(|p| xf.to_screen(*p)).collect();
        painter.add(Shape::line(pts, Stroke::new(1.1_f32, col)));
    }
    for (idx, lbl) in d.after.labels.iter().enumerate() {
        if d.label_status_after.get(idx).copied().flatten().is_some() {
            continue;
        }
        paint_sch_label_flag(
            painter,
            xf,
            lbl,
            scale_alpha(pal.label_local, dim),
            Color32::TRANSPARENT,
            true,
        );
    }

    // REMOVED symbols, wires, labels (coral)
    for (idx, sym) in d.before.symbols.iter().enumerate() {
        match d.sym_status_before.get(idx).copied().flatten() {
            Some(DiffStatus::Removed) => {
                paint_diff_symbol(
                    painter,
                    xf,
                    sym,
                    palette::DIFF_REMOVED,
                    with_alpha(palette::DIFF_REMOVED, 32),
                    palette::DIFF_REMOVED,
                    true,
                );
            }
            Some(DiffStatus::Modified) => {
                paint_diff_symbol(
                    painter,
                    xf,
                    sym,
                    scale_alpha(palette::DIFF_MODIFIED, 0.42),
                    with_alpha(palette::DIFF_MODIFIED, 18),
                    scale_alpha(palette::DIFF_MODIFIED, 0.42),
                    false,
                );
            }
            _ => {}
        }
    }
    for (idx, w) in d.before.wires.iter().enumerate() {
        if d.wire_status_before.get(idx).copied().flatten() == Some(DiffStatus::Removed)
            && w.pts.len() >= 2
        {
            let pts: Vec<Pos2> = w.pts.iter().map(|p| xf.to_screen(*p)).collect();
            painter.add(Shape::line(pts, Stroke::new(2.2_f32, palette::DIFF_REMOVED)));
        }
    }
    for (idx, lbl) in d.before.labels.iter().enumerate() {
        if d.label_status_before.get(idx).copied().flatten() == Some(DiffStatus::Removed) {
            paint_sch_label_flag(
                painter,
                xf,
                lbl,
                palette::DIFF_REMOVED,
                with_alpha(palette::DIFF_REMOVED, 36),
                true,
            );
        }
    }

    // ADDED & MODIFIED symbols, wires, labels (emerald / amber)
    for (idx, sym) in d.after.symbols.iter().enumerate() {
        match d.sym_status_after.get(idx).copied().flatten() {
            Some(DiffStatus::Added) => {
                paint_diff_symbol(
                    painter,
                    xf,
                    sym,
                    palette::DIFF_ADDED,
                    with_alpha(palette::DIFF_ADDED, 36),
                    palette::DIFF_ADDED,
                    true,
                );
            }
            Some(DiffStatus::Modified) => {
                paint_diff_symbol(
                    painter,
                    xf,
                    sym,
                    palette::DIFF_MODIFIED,
                    with_alpha(palette::DIFF_MODIFIED, 36),
                    palette::DIFF_MODIFIED,
                    true,
                );
            }
            _ => {}
        }
    }
    for (idx, w) in d.after.wires.iter().enumerate() {
        if d.wire_status_after.get(idx).copied().flatten() == Some(DiffStatus::Added)
            && w.pts.len() >= 2
        {
            let pts: Vec<Pos2> = w.pts.iter().map(|p| xf.to_screen(*p)).collect();
            painter.add(Shape::line(pts, Stroke::new(2.2_f32, palette::DIFF_ADDED)));
        }
    }
    for (idx, lbl) in d.after.labels.iter().enumerate() {
        if d.label_status_after.get(idx).copied().flatten() == Some(DiffStatus::Added) {
            paint_sch_label_flag(
                painter,
                xf,
                lbl,
                palette::DIFF_ADDED,
                with_alpha(palette::DIFF_ADDED, 36),
                true,
            );
        }
    }

    // Displacement vectors for moved symbols
    for (from, to, lbl) in &d.sym_move_vectors {
        paint_move_arrow(painter, xf, *from, *to, lbl, palette::DIFF_MODIFIED);
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_sch_single_side(
    painter: &egui::Painter,
    xf: &ViewportXform,
    sch: &SchematicDoc,
    sym_status: &[Option<DiffStatus>],
    wire_status: &[Option<DiffStatus>],
    label_status: &[Option<DiffStatus>],
    dark: bool,
) {
    let pal = SchPalette::for_theme(dark);
    if let Some([pw, ph]) = sch.paper_size {
        let outer = xf.rect_to_screen(BBox {
            min: [0.0, 0.0],
            max: [pw, ph],
            valid: true,
        });
        painter.rect_stroke(
            outer,
            CornerRadius::ZERO,
            Stroke::new(1.0_f32, pal.paper_border),
            StrokeKind::Inside,
        );
    }
    for (idx, sym) in sch.symbols.iter().enumerate() {
        if sym.bbox.valid && !sym.bbox.expand(4.0).intersects(xf.visible_world) {
            continue;
        }
        let st = sym_status.get(idx).copied().flatten();
        let (stroke, fill, pin) = match st {
            Some(s) => (s.color(), with_alpha(s.color(), 36), s.color()),
            None => (pal.symbol_stroke, pal.symbol_fill, pal.pin),
        };
        paint_diff_symbol(painter, xf, sym, stroke, fill, pin, st.is_some());
    }
    for (idx, w) in sch.wires.iter().enumerate() {
        if w.pts.len() < 2 {
            continue;
        }
        if w.bbox.valid && !w.bbox.expand(1.0).intersects(xf.visible_world) {
            continue;
        }
        let st = wire_status.get(idx).copied().flatten();
        let col = st
            .map(DiffStatus::color)
            .unwrap_or_else(|| if w.is_bus { pal.bus } else { pal.wire });
        let width = if st.is_some() {
            2.2_f32
        } else if w.is_bus {
            2.4_f32
        } else {
            1.3_f32
        };
        let pts: Vec<Pos2> = w.pts.iter().map(|p| xf.to_screen(*p)).collect();
        painter.add(Shape::line(pts, Stroke::new(width, col)));
    }
    let j_r = xf.len_px(0.45).clamp(2.0, 5.5);
    for j in &sch.junctions {
        if xf.visible_world.contains(j.at) {
            painter.circle_filled(xf.to_screen(j.at), j_r, pal.junction);
        }
    }
    let flag_bg = if dark {
        Color32::from_rgba_unmultiplied(28, 36, 44, 210)
    } else {
        Color32::from_rgba_unmultiplied(253, 250, 238, 225)
    };
    for (idx, lbl) in sch.labels.iter().enumerate() {
        let st = label_status.get(idx).copied().flatten();
        let col = st.map(DiffStatus::color).unwrap_or_else(|| match lbl.kind {
            LabelKind::Local => pal.label_local,
            LabelKind::Global => pal.label_global,
            LabelKind::Hierarchical => pal.label_hier,
        });
        paint_sch_label_flag(painter, xf, lbl, col, flag_bg, true);
    }
}

// ---------------------------------------------------------------------------
// Internal Helpers
// ---------------------------------------------------------------------------

fn diff_pcb_zones(
    before: &[PcbZone],
    after: &[PcbZone],
    changed_bbox: &mut BBox,
    items: &mut Vec<DiffChangeItem>,
) -> usize {
    let mut matched_before = vec![false; before.len()];
    let mut modified_count = 0usize;

    for az in after {
        let match_idx = before.iter().enumerate().find_map(|(bi, bz)| {
            if matched_before[bi] {
                return None;
            }
            let same_uuid = !az.uuid.is_empty() && az.uuid == bz.uuid;
            let same_sig = az.layer == bz.layer
                && az.net_name == bz.net_name
                && az.keepout == bz.keepout
                && (az.bbox.center()[0] - bz.bbox.center()[0]).hypot(az.bbox.center()[1] - bz.bbox.center()[1])
                    < 1.0;
            (same_uuid || same_sig).then_some(bi)
        });
        if let Some(bi) = match_idx {
            matched_before[bi] = true;
            let bz = &before[bi];
            if zone_fingerprint(bz) != zone_fingerprint(az) {
                modified_count += 1;
                let mut bb = bz.bbox;
                bb.include_bbox(az.bbox);
                changed_bbox.include_bbox(bb);
                items.push(DiffChangeItem {
                    category: "Zone".to_owned(),
                    label: if az.net_name.is_empty() {
                        az.layer.clone()
                    } else {
                        format!("{} ({})", az.net_name, az.layer)
                    },
                    detail: "Copper pour geometry changed".to_owned(),
                    status: DiffStatus::Modified,
                    bbox: bb,
                });
            }
        } else {
            modified_count += 1;
            changed_bbox.include_bbox(az.bbox);
            items.push(DiffChangeItem {
                category: "Zone".to_owned(),
                label: if az.net_name.is_empty() {
                    az.layer.clone()
                } else {
                    format!("{} ({})", az.net_name, az.layer)
                },
                detail: "Added copper zone".to_owned(),
                status: DiffStatus::Added,
                bbox: az.bbox,
            });
        }
    }

    for (bi, bz) in before.iter().enumerate() {
        if !matched_before[bi] {
            modified_count += 1;
            changed_bbox.include_bbox(bz.bbox);
            items.push(DiffChangeItem {
                category: "Zone".to_owned(),
                label: if bz.net_name.is_empty() {
                    bz.layer.clone()
                } else {
                    format!("{} ({})", bz.net_name, bz.layer)
                },
                detail: "Removed copper zone".to_owned(),
                status: DiffStatus::Removed,
                bbox: bz.bbox,
            });
        }
    }

    modified_count
}

fn zone_fingerprint(z: &PcbZone) -> (String, String, bool, usize, usize, i64, i64, i64, i64) {
    let filled_verts: usize = z.filled_polys.iter().map(|(v, _)| v.len()).sum();
    (
        z.layer.clone(),
        z.net_name.clone(),
        z.keepout,
        z.outline.len(),
        filled_verts,
        geom::quantize_um(z.bbox.min[0]) / 10,
        geom::quantize_um(z.bbox.min[1]) / 10,
        geom::quantize_um(z.bbox.max[0]) / 10,
        geom::quantize_um(z.bbox.max[1]) / 10,
    )
}

fn paint_diff_footprint(
    painter: &egui::Painter,
    xf: &ViewportXform,
    fp: &PcbFootprint,
    color: Color32,
    dashed_halo: bool,
) {
    let bb = footprint_bbox(fp);
    if bb.valid && !bb.expand(2.0).intersects(xf.visible_world) {
        return;
    }
    for pad in &fp.pads {
        paint_pcb_pad(painter, xf, pad, color, palette::PCB_BG, None);
    }
    if bb.valid {
        let sr = xf.rect_to_screen(bb).expand(2.0);
        painter.rect_filled(sr, CornerRadius::same(2), with_alpha(color, if dashed_halo { 20 } else { 32 }));
        painter.rect_stroke(
            sr,
            CornerRadius::same(2),
            Stroke::new(if dashed_halo { 1.1_f32 } else { 1.6_f32 }, color),
            StrokeKind::Outside,
        );
        let text_px = xf.len_px(1.1).min(13.0);
        if text_px >= 6.0 && !fp.reference.is_empty() {
            let g = painter.layout_no_wrap(fp.reference.clone(), FontId::monospace(text_px), color);
            painter.galley(
                Pos2::new(sr.center().x - g.size().x * 0.5, sr.top() - g.size().y - 1.5),
                g,
                color,
            );
        }
    }
}

fn paint_diff_symbol(
    painter: &egui::Painter,
    xf: &ViewportXform,
    sym: &SchSymbol,
    stroke: Color32,
    fill: Color32,
    pin_col: Color32,
    halo: bool,
) {
    for prim in &sym.prims {
        paint_sch_prim(painter, xf, prim, stroke, fill, if halo { 1.5 } else { 1.0 });
    }
    for pin in &sym.pins {
        if pin.hidden {
            continue;
        }
        painter.line_segment(
            [xf.to_screen(pin.tip), xf.to_screen(pin.body)],
            Stroke::new(if halo { 1.5_f32 } else { 1.0_f32 }, pin_col),
        );
    }
    if halo && sym.bbox.valid {
        let sr = xf.rect_to_screen(sym.bbox).expand(3.0);
        painter.rect_stroke(
            sr,
            CornerRadius::same(3),
            Stroke::new(1.5_f32, stroke),
            StrokeKind::Outside,
        );
        let ref_px = xf.len_px(1.25).clamp(5.5, 13.0);
        if !sym.reference.is_empty() && !sym.reference.starts_with('#') {
            let g = painter.layout_no_wrap(sym.reference.clone(), FontId::monospace(ref_px), stroke);
            painter.galley(
                Pos2::new(sr.center().x - g.size().x * 0.5, sr.top() - g.size().y - 2.0),
                g,
                stroke,
            );
        }
    }
}

fn paint_move_arrow(
    painter: &egui::Painter,
    xf: &ViewportXform,
    from: [f64; 2],
    to: [f64; 2],
    label: &str,
    color: Color32,
) {
    let a = xf.to_screen(from);
    let b = xf.to_screen(to);
    let delta = b - a;
    let len = delta.length();
    if len < 3.0 {
        return;
    }
    let dir = delta / len;
    let perp = Vec2::new(-dir.y, dir.x);
    painter.circle_filled(a, 2.8, with_alpha(color, 180));
    painter.line_segment([a, b], Stroke::new(1.8_f32, color));

    let head = len.min(9.0).max(5.0);
    let tip_back = b - dir * head;
    let left = tip_back + perp * (head * 0.45);
    let right = tip_back - perp * (head * 0.45);
    painter.add(Shape::convex_polygon(vec![b, left, right], color, Stroke::NONE));

    if len >= 22.0 && !label.is_empty() {
        let mid = Pos2::new((a.x + b.x) * 0.5, (a.y + b.y) * 0.5);
        let g = painter.layout_no_wrap(label.to_owned(), FontId::monospace(9.5_f32), color);
        painter.galley(Pos2::new(mid.x + 3.0, mid.y - g.size().y - 2.0), g, color);
    }
}

fn paint_thumb_box(
    painter: &egui::Painter,
    xf: &ViewportXform,
    bb: BBox,
    color: Color32,
    stroke_w: f32,
) {
    if !bb.valid {
        return;
    }
    let sr = xf.rect_to_screen(bb);
    if sr.width() < 2.5 && sr.height() < 2.5 {
        painter.circle_filled(sr.center(), stroke_w.max(1.8), color);
    } else {
        painter.rect_filled(sr, CornerRadius::same(1), with_alpha(color, 64));
        painter.rect_stroke(
            sr,
            CornerRadius::same(1),
            Stroke::new(stroke_w, color),
            StrokeKind::Outside,
        );
    }
}

fn paint_changed_bbox_ring(
    painter: &egui::Painter,
    xf: &ViewportXform,
    changed_bbox: BBox,
    stroke_w: f32,
) {
    if !changed_bbox.valid {
        return;
    }
    let sr = xf.rect_to_screen(changed_bbox).expand(2.5);
    painter.rect_stroke(
        sr,
        CornerRadius::same(3),
        Stroke::new(stroke_w.max(1.0), with_alpha(palette::DIFF_MODIFIED, 185)),
        StrokeKind::Outside,
    );
}

fn paint_side_pill(
    painter: &egui::Painter,
    min: Pos2,
    text: &str,
    accent: Color32,
    on_dark: bool,
) {
    let g = painter.layout_no_wrap(text.to_owned(), FontId::monospace(9.5_f32), accent);
    let r = Rect::from_min_size(min, Vec2::new(g.size().x + 12.0, 18.0));
    painter.rect(
        r,
        CornerRadius::same(9),
        if on_dark {
            Color32::from_rgba_unmultiplied(18, 25, 31, 224)
        } else {
            Color32::from_rgba_unmultiplied(252, 250, 244, 232)
        },
        Stroke::new(0.85_f32, with_alpha(accent, 170)),
        StrokeKind::Inside,
    );
    painter.galley(
        Pos2::new(r.left() + 6.0, r.center().y - g.size().y * 0.5),
        g,
        accent,
    );
}

fn paint_side_pill_right(
    painter: &egui::Painter,
    right_top: Pos2,
    text: &str,
    accent: Color32,
    on_dark: bool,
) {
    let g = painter.layout_no_wrap(text.to_owned(), FontId::monospace(9.5_f32), accent);
    let w = g.size().x + 12.0;
    paint_side_pill(
        painter,
        Pos2::new(right_top.x - w, right_top.y),
        text,
        accent,
        on_dark,
    );
}

fn diff_hud_btn(ui: &mut Ui, label: &str, color: Color32, active: bool) -> egui::Response {
    ui.add(
        egui::Button::new(RichText::new(label).size(11.0_f32).color(color))
            .fill(if active {
                scale_alpha(color, 0.16)
            } else {
                Color32::TRANSPARENT
            })
            .stroke(Stroke::NONE)
            .corner_radius(CornerRadius::same(4))
            .min_size(Vec2::new(18.0, 20.0)),
    )
}

fn footprint_bbox(fp: &PcbFootprint) -> BBox {
    if fp.bbox.valid {
        fp.bbox
    } else {
        BBox {
            min: [fp.at[0] - 0.8, fp.at[1] - 0.8],
            max: [fp.at[0] + 0.8, fp.at[1] + 0.8],
            valid: true,
        }
    }
}

fn symbol_bbox(sym: &SchSymbol) -> BBox {
    if sym.bbox.valid {
        sym.bbox
    } else {
        BBox {
            min: [sym.at[0] - 2.0, sym.at[1] - 2.0],
            max: [sym.at[0] + 2.0, sym.at[1] + 2.0],
            valid: true,
        }
    }
}

fn footprint_label(fp: &PcbFootprint) -> String {
    if !fp.reference.is_empty() {
        fp.reference.clone()
    } else if !fp.lib_id.is_empty() {
        fp.lib_id.clone()
    } else {
        "Footprint".to_owned()
    }
}

fn symbol_label(sym: &SchSymbol) -> String {
    if !sym.reference.is_empty() && !sym.reference.starts_with('#') {
        sym.reference.clone()
    } else if !sym.value.is_empty() {
        sym.value.clone()
    } else {
        sym.lib_id.clone()
    }
}

fn pad_layer_color(pad: &super::model::PcbPad, fp_layer: &str) -> Color32 {
    match pad.kind {
        PadKind::ThruHole => Color32::from_rgb(228, 194, 102),
        PadKind::NpThruHole => Color32::from_rgb(168, 184, 198),
        PadKind::Smd | PadKind::Connect => {
            let cu = pad
                .layers
                .iter()
                .find(|l| l.ends_with(".Cu"))
                .map(String::as_str)
                .unwrap_or(fp_layer);
            palette::pcb_layer_style(cu).color
        }
    }
}

fn is_edge_graphic(g: &PcbGraphic) -> bool {
    matches!(
        g,
        PcbGraphic::Line { layer, .. }
            | PcbGraphic::Rect { layer, .. }
            | PcbGraphic::Circle { layer, .. }
            | PcbGraphic::Poly { layer, .. }
            if layer == "Edge.Cuts"
    )
}

fn is_silk_graphic(g: &PcbGraphic) -> bool {
    matches!(
        g,
        PcbGraphic::Line { layer, .. }
            | PcbGraphic::Rect { layer, .. }
            | PcbGraphic::Circle { layer, .. }
            | PcbGraphic::Poly { layer, .. }
            if layer.contains("Silk")
    )
}

fn dist2(a: [f64; 2], b: [f64; 2]) -> f64 {
    let dx = a[0] - b[0];
    let dy = a[1] - b[1];
    dx * dx + dy * dy
}

fn angle_diff_deg(a: f64, b: f64) -> f64 {
    ((b - a + 540.0).rem_euclid(360.0) - 180.0).abs()
}

fn plural<'a>(n: usize, singular: &'a str, plural: &'a str) -> &'a str {
    if n == 1 {
        singular
    } else {
        plural
    }
}
