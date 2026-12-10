//! Interactive SPICE circuit renderer (`SpiceCircuitRenderer`), vector canvas
//! view (`SpiceCircuitView`), hit-testing, inspector, and floating HUD.

use super::layout::dist_sq_point_to_segment;
use super::model::{
    ComponentKind, NetKind, RailStubKind, SimKind, SpiceNetlist, SpiceScope, looks_anonymous_net,
    truncate_chars, truncate_chars_cow,
};
use super::parse::parse_spice_netlist;
use super::symbols::{
    SpiceGalleyCache, floating_glass_bg, paint_arrowhead, paint_component_symbol,
    paint_gnd_symbol, paint_net_pill, paint_supply_symbol,
};
use super::super::{
    FileProbe, FileRenderer, MetadataChip, RenderInput, RenderProfile, RenderedView,
    RendererDescriptor, RendererGroup, ShellAction, ViewCapabilities, ViewCommand,
};
use crate::desktop::{design, theme};
use eframe::egui::{
    self, Align, Color32, CursorIcon, Pos2, Rect, RichText, Sense, Shape, Stroke, StrokeKind, Ui,
    UiBuilder, Vec2,
};
use std::borrow::Cow;
use std::collections::HashSet;
use std::fmt::Write as _;
use std::sync::OnceLock;

const MAX_SPICE_BYTES: u64 = 4 * 1024 * 1024;
const MIN_ZOOM: f32 = 0.20;
const MAX_ZOOM: f32 = 4.50;
const FIT_SAFE_TOP_INSET: f32 = 62.0_f32;
const FIT_SAFE_BOTTOM_INSET: f32 = 42.0_f32;
const FIT_SAFE_SIDE_INSET: f32 = 28.0_f32;

/// Built-in interactive SPICE circuit topology schematic renderer.
pub struct SpiceCircuitRenderer;

impl SpiceCircuitRenderer {
    pub fn new() -> Self {
        Self
    }
}

impl Default for SpiceCircuitRenderer {
    fn default() -> Self {
        Self::new()
    }
}

impl FileRenderer for SpiceCircuitRenderer {
    fn descriptor(&self) -> &RendererDescriptor {
        static DESC: OnceLock<RendererDescriptor> = OnceLock::new();
        DESC.get_or_init(|| {
            RendererDescriptor::builtin(
                "builtin.spice_circuit",
                "Circuit Topology",
                RendererGroup::Visual,
                86,
                Some(MAX_SPICE_BYTES),
                true,
                "Interactive SPICE circuit topology schematic with electrical symbols and net highlighting",
            )
        })
    }

    fn score(&self, probe: &FileProbe, profile: RenderProfile) -> Option<i16> {
        if !probe.is_text {
            return None;
        }
        if probe.size > MAX_SPICE_BYTES {
            return None;
        }
        if let Some(limit) = profile.max_bytes() {
            if probe.size > limit {
                return None;
            }
        }
        if probe.format_id == "spice"
            || matches!(probe.ext.as_str(), "cir" | "sp" | "spice" | "ckt")
        {
            return Some(86);
        }
        None
    }

    fn render(&self, input: &RenderInput) -> Result<Box<dyn RenderedView>, String> {
        let (source, truncated) = input.read_text_capped(MAX_SPICE_BYTES)?;
        if truncated {
            return Err("SPICE netlist exceeds the 4 MiB topology render limit.".into());
        }
        let netlist = parse_spice_netlist(&source, &input.display_name)?;
        Ok(Box::new(SpiceCircuitView::new(netlist)))
    }
}

// ============================================================================
// Interactive Vector Canvas View
// ============================================================================

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Selection {
    Component(usize),
    Net(usize),
    Coupling(usize),
}

enum HighlightedNets {
    None,
    Single(usize),
    Small { len: usize, items: [usize; 8] },
    Many(HashSet<usize>),
}

impl HighlightedNets {
    fn contains(&self, net_idx: usize) -> bool {
        match self {
            Self::None => false,
            Self::Single(ni) => *ni == net_idx,
            Self::Small { len, items } => items[..*len].contains(&net_idx),
            Self::Many(set) => set.contains(&net_idx),
        }
    }

    fn insert(&mut self, net_idx: usize) {
        match self {
            Self::None => *self = Self::Single(net_idx),
            Self::Single(existing) => {
                if *existing != net_idx {
                    let mut items = [0usize; 8];
                    items[0] = *existing;
                    items[1] = net_idx;
                    *self = Self::Small { len: 2, items };
                }
            }
            Self::Small { len, items } => {
                if !items[..*len].contains(&net_idx) {
                    if *len < items.len() {
                        items[*len] = net_idx;
                        *len += 1;
                    } else {
                        let mut set: HashSet<usize> = items.iter().copied().collect();
                        set.insert(net_idx);
                        *self = Self::Many(set);
                    }
                }
            }
            Self::Many(set) => {
                set.insert(net_idx);
            }
        }
    }
}

fn compute_highlighted_nets(scope: &SpiceScope, selection: Option<Selection>) -> HighlightedNets {
    let mut set = HighlightedNets::None;
    match selection {
        Some(Selection::Net(ni)) => {
            set.insert(ni);
        }
        Some(Selection::Component(ci)) => {
            if let Some(comp) = scope.components.get(ci) {
                for p in &comp.pins {
                    set.insert(p.net_idx);
                }
            }
        }
        Some(Selection::Coupling(ki)) => {
            if let Some(k) = scope.couplings.get(ki) {
                for &ci in &k.comp_indices {
                    if let Some(comp) = scope.components.get(ci) {
                        for p in &comp.pins {
                            set.insert(p.net_idx);
                        }
                    }
                }
            }
        }
        None => {}
    }
    set
}

struct SpiceCircuitView {
    netlist: SpiceNetlist,
    zoom: f32,
    pan: Vec2,
    fit_pending: bool,
    selection: Option<Selection>,
    show_nets_drawer: bool,
    find_query: String,
    find_comp_matches: Vec<bool>,
    find_net_matches: Vec<bool>,
    find_coupling_matches: Vec<bool>,
    find_total_matches: usize,
    hud_sim_badges: Vec<(SimKind, String)>,
    hud_param_label: String,
    hud_param_tip: String,
    galley_cache: SpiceGalleyCache,
    last_hud_rect: Option<Rect>,
    last_inspector_rect: Option<Rect>,
    last_title_rect: Option<Rect>,
}

impl SpiceCircuitView {
    fn new(netlist: SpiceNetlist) -> Self {
        let param_tip_raw: String = if netlist.params.is_empty() {
            String::new()
        } else {
            let pairs: Vec<String> = netlist
                .params
                .iter()
                .take(10)
                .map(|pr| format!("{}={}", pr.name, pr.value))
                .collect();
            format!("\n.param {}", pairs.join("  "))
        };
        let mut seen_sim: Vec<(SimKind, String)> = Vec::new();
        for sim in &netlist.sim_directives {
            if let Some(existing) = seen_sim.iter_mut().find(|(k, _)| *k == sim.kind) {
                existing.1.push('\n');
                existing.1.push_str(&sim.raw_line);
            } else {
                seen_sim.push((sim.kind, sim.raw_line.clone()));
            }
        }
        seen_sim.truncate(3);
        if !param_tip_raw.is_empty() {
            for (_, tip) in &mut seen_sim {
                tip.push_str(&param_tip_raw);
            }
        }
        let hud_param_label = if netlist.params.is_empty() {
            String::new()
        } else {
            format!(".param ({})", netlist.params.len())
        };
        let hud_param_tip = param_tip_raw.trim().to_owned();

        Self {
            netlist,
            zoom: 1.0,
            pan: Vec2::ZERO,
            fit_pending: true,
            selection: None,
            show_nets_drawer: false,
            find_query: String::new(),
            find_comp_matches: Vec::new(),
            find_net_matches: Vec::new(),
            find_coupling_matches: Vec::new(),
            find_total_matches: 0,
            hud_sim_badges: seen_sim,
            hud_param_label,
            hud_param_tip,
            galley_cache: SpiceGalleyCache::default(),
            last_hud_rect: None,
            last_inspector_rect: None,
            last_title_rect: None,
        }
    }

    fn active_scope(&self) -> &SpiceScope {
        let idx = self
            .netlist
            .active_scope
            .min(self.netlist.scopes.len().saturating_sub(1));
        &self.netlist.scopes[idx]
    }

    fn switch_scope(&mut self, idx: usize) {
        if idx < self.netlist.scopes.len() && idx != self.netlist.active_scope {
            self.netlist.active_scope = idx;
            self.selection = None;
            self.fit_pending = true;
            self.rebuild_find_cache();
        }
    }

    fn apply_fit(&mut self, canvas_rect: Rect, bounds: Rect) {
        let (zoom, pan) = compute_fit_view(canvas_rect, bounds);
        self.zoom = zoom;
        self.pan = pan;
    }

    fn rebuild_find_cache(&mut self) {
        let needle = self.find_query.trim().to_ascii_lowercase();
        if needle.is_empty() {
            self.find_comp_matches.clear();
            self.find_net_matches.clear();
            self.find_coupling_matches.clear();
            self.find_total_matches = 0;
            return;
        }
        let scope_idx = self
            .netlist
            .active_scope
            .min(self.netlist.scopes.len().saturating_sub(1));
        let scope = &self.netlist.scopes[scope_idx];

        let mut net_matches = Vec::with_capacity(scope.nets.len());
        let mut net_hits = 0usize;
        for net in &scope.nets {
            let matched = net.name.to_ascii_lowercase().contains(&needle);
            if matched {
                net_hits += 1;
            }
            net_matches.push(matched);
        }

        let mut comp_matches = Vec::with_capacity(scope.components.len());
        let mut comp_hits = 0usize;
        for comp in &scope.components {
            let matched = comp.refdes.to_ascii_lowercase().contains(&needle)
                || comp.value.to_ascii_lowercase().contains(&needle)
                || comp.kind.display_type().to_ascii_lowercase().contains(&needle)
                || comp
                    .model_ref
                    .as_deref()
                    .is_some_and(|m| m.to_ascii_lowercase().contains(&needle))
                || comp
                    .pins
                    .iter()
                    .any(|p| net_matches.get(p.net_idx).copied().unwrap_or(false));
            if matched {
                comp_hits += 1;
            }
            comp_matches.push(matched);
        }

        let coupling_matches: Vec<bool> = scope
            .couplings
            .iter()
            .map(|k| k.refdes.to_ascii_lowercase().contains(&needle))
            .collect();

        self.find_net_matches = net_matches;
        self.find_comp_matches = comp_matches;
        self.find_coupling_matches = coupling_matches;
        self.find_total_matches = comp_hits + net_hits;
    }

    fn format_copy_summary(&self) -> String {
        let scope = self.active_scope();
        let mut out = String::new();
        let _ = writeln!(out, "* {} ({})", self.netlist.title, scope.name);
        match self.selection {
            Some(Selection::Component(ci)) => {
                if let Some(comp) = scope.components.get(ci) {
                    let _ = writeln!(out, "{}", comp.raw_line);
                    return out;
                }
            }
            Some(Selection::Net(ni)) => {
                if let Some(net) = scope.nets.get(ni) {
                    let _ = writeln!(out, "Net {} ({}):", net.name, net.kind.label());
                    for &(ci, pi) in &net.pins {
                        if let Some(comp) = scope.components.get(ci) {
                            let pl = comp
                                .pins
                                .get(pi)
                                .map(|p| p.pin_label.as_str())
                                .unwrap_or("?");
                            let _ = writeln!(out, "  {}.{} ({})", comp.refdes, pl, comp.value);
                        }
                    }
                    return out;
                }
            }
            Some(Selection::Coupling(ki)) => {
                if let Some(k) = scope.couplings.get(ki) {
                    let _ = writeln!(out, "{}", k.raw_line);
                    return out;
                }
            }
            None => {}
        }
        let _ = writeln!(
            out,
            "* {} components, {} nets, {} models",
            scope.components.len(),
            scope.nets.len(),
            self.netlist.models.len()
        );
        for comp in &scope.components {
            let _ = writeln!(out, "{}", comp.raw_line);
        }
        for k in &scope.couplings {
            let _ = writeln!(out, "{}", k.raw_line);
        }
        for sim in &self.netlist.sim_directives {
            let _ = writeln!(out, "{}", sim.raw_line);
        }
        out
    }
}

impl RenderedView for SpiceCircuitView {
    fn renderer_id(&self) -> &str {
        "builtin.spice_circuit"
    }

    fn label(&self) -> &str {
        "Circuit Topology"
    }

    fn capabilities(&self) -> ViewCapabilities {
        ViewCapabilities {
            searchable: true,
            copyable: true,
            zoomable: false,
            wrappable: false,
        }
    }

    fn on_command(&mut self, cmd: ViewCommand, ctx: &egui::Context) {
        match cmd {
            ViewCommand::Find(q) => {
                if self.find_query != q {
                    self.find_query = q;
                    self.rebuild_find_cache();
                }
            }
            ViewCommand::Copy => {
                ctx.copy_text(self.format_copy_summary());
            }
            ViewCommand::ResetZoom => {
                self.fit_pending = true;
            }
            ViewCommand::ToggleWrap => {}
        }
    }

    fn metadata_chips(&self) -> Vec<MetadataChip> {
        let scope = self.active_scope();
        let mut chips = vec![
            MetadataChip::tinted("SPICE", theme::ACCENT),
            MetadataChip::plain(format!("{} parts", scope.components.len())),
            MetadataChip::plain(format!("{} nets", scope.nets.len())),
        ];
        if !scope.couplings.is_empty() {
            chips.push(MetadataChip::tinted(
                format!("{} XFMR", scope.couplings.len()),
                theme::TEAL,
            ));
        }
        if let Some(sim) = self.netlist.sim_directives.first() {
            chips.push(MetadataChip::tinted(sim.kind.badge(), theme::BLUE));
        }
        if !self.find_query.trim().is_empty() {
            let total = self.find_total_matches;
            chips.push(MetadataChip::tinted(
                format!("{total} match{}", if total == 1 { "" } else { "es" }),
                if total > 0 { theme::GREEN } else { theme::ACCENT },
            ));
        }
        chips
    }

    fn ui(&mut self, ui: &mut Ui, actions: &mut Vec<ShellAction>) {
        let dark = ui.visuals().dark_mode;
        let p = theme::palette(ui);

        // Canvas-first 0px top toolbar: claim the full available rect immediately.
        let canvas_rect = ui.available_rect_before_wrap();
        if canvas_rect.width() < 24.0_f32 || canvas_rect.height() < 24.0_f32 {
            return;
        }
        let response = ui.allocate_rect(canvas_rect, Sense::click_and_drag());

        let bounds = self.active_scope().layout.bounds;
        if self.fit_pending {
            self.apply_fit(canvas_rect, bounds);
            self.fit_pending = false;
        }

        // Keyboard shortcuts when canvas has focus/no text field active.
        if !ui.ctx().wants_keyboard_input() && !egui::Popup::is_any_open(ui.ctx()) {
            let zoom_in = ui.input_mut(|i| {
                i.consume_key(egui::Modifiers::NONE, egui::Key::Plus)
                    || i.consume_key(egui::Modifiers::SHIFT, egui::Key::Plus)
                    || i.consume_key(egui::Modifiers::NONE, egui::Key::Equals)
            });
            let zoom_out = ui.input_mut(|i| {
                i.consume_key(egui::Modifiers::NONE, egui::Key::Minus)
                    || i.consume_key(egui::Modifiers::SHIFT, egui::Key::Minus)
            });
            let fit_key = ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Num0));
            let esc_key = ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));

            if fit_key {
                self.apply_fit(canvas_rect, bounds);
            } else if zoom_in {
                self.zoom = (self.zoom * 1.2_f32).clamp(MIN_ZOOM, MAX_ZOOM);
            } else if zoom_out {
                self.zoom = (self.zoom / 1.2_f32).clamp(MIN_ZOOM, MAX_ZOOM);
            }
            if esc_key {
                self.selection = None;
                self.show_nets_drawer = false;
            }
        }

        let pointer_pos = ui.input(|i| i.pointer.hover_pos());
        let pointer_over_overlay = pointer_pos.is_some_and(|pos| {
            self.last_hud_rect.is_some_and(|r| r.contains(pos))
                || self.last_inspector_rect.is_some_and(|r| r.contains(pos))
                || self.last_title_rect.is_some_and(|r| r.contains(pos))
        });

        // Pointer-anchored scroll zoom & drag pan (only when not hovering floating overlays).
        if response.hovered() && !pointer_over_overlay {
            let scroll_y = ui.input(|i| i.smooth_scroll_delta.y);
            let pinch = ui.input(|i| i.zoom_delta());
            let factor = if (pinch - 1.0_f32).abs() > 0.002_f32 {
                pinch
            } else if scroll_y.abs() > 0.1_f32 {
                (scroll_y * 0.0022_f32).exp()
            } else {
                1.0_f32
            };
            if (factor - 1.0_f32).abs() > 0.001_f32 {
                let old_zoom = self.zoom;
                let new_zoom = (old_zoom * factor).clamp(MIN_ZOOM, MAX_ZOOM);
                if let Some(cursor) = pointer_pos {
                    let center = canvas_rect.center();
                    let rel = cursor - center - self.pan;
                    let ratio = new_zoom / old_zoom.max(0.001_f32);
                    self.pan = cursor - center - rel * ratio;
                }
                self.zoom = new_zoom;
            }
        }

        if response.dragged() && !pointer_over_overlay {
            self.pan += response.drag_delta();
            ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
        }

        if response.double_clicked() && !pointer_over_overlay {
            self.apply_fit(canvas_rect, bounds);
        }

        let scale = self.zoom;
        let world_center = bounds.center();
        let screen_origin = canvas_rect.center() + self.pan;
        let to_screen = |pt: Pos2| -> Pos2 {
            Pos2::new(
                screen_origin.x + (pt.x - world_center.x) * scale,
                screen_origin.y + (pt.y - world_center.y) * scale,
            )
        };
        let to_world = |pt: Pos2| -> Pos2 {
            Pos2::new(
                world_center.x + (pt.x - screen_origin.x) / scale.max(0.01_f32),
                world_center.y + (pt.y - screen_origin.y) / scale.max(0.01_f32),
            )
        };

        // Hit-test hover and clicks on components, couplings, and nets.
        let hovered_item = if !pointer_over_overlay && response.hovered() {
            pointer_pos.and_then(|sp| hit_test_schematic(self.active_scope(), to_world(sp), scale))
        } else {
            None
        };
        if hovered_item.is_some() && !response.dragged() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        if response.clicked() && !pointer_over_overlay {
            self.selection = hovered_item;
        }

        // Paint schematic canvas.
        let painter = ui.painter_at(canvas_rect);
        painter.rect_filled(canvas_rect, 0, p.canvas);
        let grid_step = (28.0_f32 * scale).clamp(14.0_f32, 56.0_f32);
        paint_dot_grid(&painter, canvas_rect, screen_origin, grid_step, p);

        self.galley_cache
            .begin_frame(ui.ctx().pixels_per_point().to_bits());
        self.paint_schematic(&painter, canvas_rect, &to_screen, scale, hovered_item, p, dark);

        // Subtle border around canvas viewport.
        painter.rect_stroke(
            canvas_rect,
            0,
            Stroke::new(1.0_f32, p.hairline),
            StrokeKind::Inside,
        );

        // Floating overlays (0px top toolbar).
        self.show_floating_title_pill(ui, canvas_rect, p, dark);
        self.show_floating_inspector_or_nets(ui, canvas_rect, p, dark, actions);
        self.show_floating_bottom_hud(ui, canvas_rect, bounds, p, dark);
    }
}

impl SpiceCircuitView {
    #[allow(clippy::too_many_arguments)]
    fn paint_schematic(
        &mut self,
        painter: &egui::Painter,
        canvas_rect: Rect,
        to_screen: &impl Fn(Pos2) -> Pos2,
        scale: f32,
        hovered: Option<Selection>,
        p: theme::Palette,
        dark: bool,
    ) {
        let scope_idx = self
            .netlist
            .active_scope
            .min(self.netlist.scopes.len().saturating_sub(1));
        let scope = &self.netlist.scopes[scope_idx];
        let selection = self.selection;
        let highlighted_nets = compute_highlighted_nets(scope, selection);
        let find_comp = &self.find_comp_matches;
        let find_net = &self.find_net_matches;
        let find_coupling = &self.find_coupling_matches;
        let galleys = &mut self.galley_cache;
        let has_net_focus = matches!(selection, Some(Selection::Net(_)));
        let has_any_selection = selection.is_some();
        let scale_sqrt = scale.sqrt();
        let dot_r = (3.2_f32 * scale_sqrt).clamp(2.2_f32, 4.8_f32);
        let dot_cull_rect = canvas_rect.expand(12.0_f32);
        let pill_cull_rect = canvas_rect.expand(84.0_f32);

        // 1. Paint nets (bus rails, wires, rail stubs, junction dots), deferring pills
        //    so no wire segment ever strikes across a net tag.
        let mut pending_net_pills: Vec<(Pos2, &str, Color32, bool)> = Vec::new();
        for rn in &scope.layout.nets {
            let Some(net_bounds) = rn.bounds else {
                continue;
            };
            let net_sr = Rect::from_min_max(to_screen(net_bounds.min), to_screen(net_bounds.max));
            if !net_sr.expand(120.0_f32).intersects(canvas_rect) {
                continue;
            }
            let Some(net) = scope.nets.get(rn.net_idx) else {
                continue;
            };
            let is_selected_net = selection == Some(Selection::Net(rn.net_idx));
            let is_highlighted = highlighted_nets.contains(rn.net_idx);
            let is_hovered = hovered == Some(Selection::Net(rn.net_idx));
            let is_found = find_net.get(rn.net_idx).copied().unwrap_or(false);

            let base_color = net_base_color(net.kind, p);
            let active_color = if is_found {
                p.amber
            } else if is_selected_net || is_highlighted {
                p.accent
            } else if is_hovered {
                p.blue
            } else if has_net_focus {
                base_color.gamma_multiply(0.28_f32)
            } else if has_any_selection {
                base_color.gamma_multiply(0.45_f32)
            } else {
                base_color
            };

            let wire_w = if is_selected_net || is_found {
                (2.6_f32 * scale_sqrt).clamp(2.0_f32, 4.0_f32)
            } else if is_highlighted || is_hovered {
                (2.1_f32 * scale_sqrt).clamp(1.6_f32, 3.2_f32)
            } else {
                (1.4_f32 * scale_sqrt).clamp(1.0_f32, 2.2_f32)
            };

            let draw_glow = is_selected_net || is_found || is_highlighted;
            let glow_color = if is_found {
                p.amber.gamma_multiply(0.32_f32)
            } else {
                p.accent.gamma_multiply(0.28_f32)
            };

            // Rail bus bar (top Supply / bottom Ground).
            if let Some([a, b]) = rn.rail_bar {
                let sa = to_screen(a);
                let sb = to_screen(b);
                if segment_near_rect(sa, sb, canvas_rect) {
                    if draw_glow {
                        painter.line_segment([sa, sb], Stroke::new(wire_w + 4.5_f32, glow_color));
                    }
                    painter.line_segment([sa, sb], Stroke::new(wire_w + 0.8_f32, active_color));
                }
                if let Some(lbl_pos) = rn.label_pos {
                    let sp = to_screen(lbl_pos);
                    if pill_cull_rect.contains(sp) {
                        pending_net_pills.push((sp, net.rail_label.as_str(), active_color, true));
                    }
                }
            }

            // Routed orthogonal segments.
            for &[a, b] in &rn.segments {
                let sa = to_screen(a);
                let sb = to_screen(b);
                if !segment_near_rect(sa, sb, canvas_rect) {
                    continue;
                }
                if draw_glow {
                    painter.line_segment([sa, sb], Stroke::new(wire_w + 4.0_f32, glow_color));
                }
                painter.line_segment([sa, sb], Stroke::new(wire_w, active_color));
            }

            // Local ground / supply stubs (culled against canvas viewport).
            for stub in &rn.stubs {
                let sa = to_screen(stub.pin_pos);
                let sb = to_screen(stub.end_pos);
                let stub_cull = match stub.kind {
                    RailStubKind::GroundSymbol => Rect::from_two_pos(sa, sb).expand(24.0_f32),
                    RailStubKind::SupplyTag => {
                        Rect::from_two_pos(sa, sb).expand2(Vec2::new(96.0_f32, 36.0_f32))
                    }
                };
                if !stub_cull.intersects(canvas_rect) {
                    continue;
                }
                if draw_glow {
                    painter.line_segment([sa, sb], Stroke::new(wire_w + 4.0_f32, glow_color));
                }
                painter.line_segment([sa, sb], Stroke::new(wire_w, active_color));
                match stub.kind {
                    RailStubKind::GroundSymbol => {
                        paint_gnd_symbol(painter, sb, scale, active_color, wire_w);
                    }
                    RailStubKind::SupplyTag => {
                        paint_supply_symbol(
                            painter,
                            galleys,
                            sb,
                            &net.name,
                            scale,
                            scale_sqrt,
                            active_color,
                            p,
                            dark,
                        );
                    }
                }
            }

            // Junction dots.
            for &j in &rn.junctions {
                let sj = to_screen(j);
                if dot_cull_rect.contains(sj) {
                    painter.circle_filled(sj, dot_r, active_color);
                }
            }

            // Named signal net tag.
            if rn.rail_bar.is_none() {
                let show_label = is_selected_net
                    || is_hovered
                    || is_found
                    || is_highlighted
                    || (scale >= 0.62_f32 && !looks_anonymous_net(&net.name));
                if show_label {
                    if let Some(lp) = rn.label_pos {
                        let sp = to_screen(lp);
                        if pill_cull_rect.contains(sp) {
                            pending_net_pills.push((
                                sp,
                                net.name.as_str(),
                                active_color,
                                is_selected_net || is_found,
                            ));
                        }
                    }
                }
            }
        }

        for &(sp, text, color, emphasized) in pending_net_pills.iter().filter(|(_, _, _, em)| !em) {
            paint_net_pill(painter, galleys, sp, text, color, p, dark, scale_sqrt, emphasized);
        }
        for &(sp, text, color, emphasized) in pending_net_pills.iter().filter(|(_, _, _, em)| *em) {
            paint_net_pill(painter, galleys, sp, text, color, p, dark, scale_sqrt, emphasized);
        }

        // 2. Paint K-transformer dashed magnetic coupling arcs.
        let coupling_arr_len = (7.5_f32 * scale_sqrt).clamp(5.0_f32, 10.0_f32);
        let coupling_dot_r = (3.0_f32 * scale_sqrt).clamp(2.0_f32, 4.5_f32);
        let coupling_dash = (6.0_f32 * scale).clamp(3.5_f32, 11.0_f32);
        let coupling_gap = (4.0_f32 * scale).clamp(2.5_f32, 8.0_f32);
        for kc in &scope.layout.couplings {
            let k_sr = Rect::from_min_max(to_screen(kc.bounds.min), to_screen(kc.bounds.max));
            if !k_sr.expand(100.0_f32).intersects(canvas_rect) {
                continue;
            }
            let Some(k) = scope.couplings.get(kc.coupling_idx) else {
                continue;
            };
            let is_sel = selection == Some(Selection::Coupling(kc.coupling_idx));
            let is_hov = hovered == Some(Selection::Coupling(kc.coupling_idx));
            let is_found = find_coupling.get(kc.coupling_idx).copied().unwrap_or(false);
            let col = if is_found {
                p.amber
            } else if is_sel {
                p.accent
            } else if is_hov {
                p.blue
            } else {
                p.teal
            };
            let p0 = to_screen(kc.from_pos);
            let pc = to_screen(kc.control_pos);
            let p1 = to_screen(kc.to_pos);
            let arc_pts = sample_quadratic_bezier_array::<19>(p0, pc, p1);
            let stroke = Stroke::new(if is_sel || is_found { 2.2_f32 } else { 1.5_f32 }, col);
            painter.extend(Shape::dashed_line(&arc_pts, stroke, coupling_dash, coupling_gap));

            // Double arrowheads on both ends of the magnetic coupling arc.
            let d0 = arc_pts[0] - arc_pts[1];
            paint_arrowhead(painter, arc_pts[0], d0, coupling_arr_len, col);
            let last = arc_pts.len() - 1;
            let d1 = arc_pts[last] - arc_pts[last - 1];
            paint_arrowhead(painter, arc_pts[last], d1, coupling_arr_len, col);

            // Phase polarity dots on coupled inductors.
            for &dp in &kc.dot_positions {
                let sdp = to_screen(dp);
                if dot_cull_rect.contains(sdp) {
                    painter.circle_filled(sdp, coupling_dot_r, col);
                }
            }

            // Coupling label pill (`K1 · k=0.99`).
            let badge_sp = to_screen(kc.badge_pos);
            if canvas_rect.expand(96.0_f32).contains(badge_sp) {
                paint_net_pill(
                    painter,
                    galleys,
                    badge_sp,
                    &k.badge_label,
                    col,
                    p,
                    dark,
                    scale_sqrt,
                    is_sel || is_found,
                );
            }
        }

        // 3. Paint electrical schematic symbols & component labels.
        let pin_cull_rect = canvas_rect.expand(16.0_f32);
        let pin_focus_r = (4.2_f32 * scale_sqrt).clamp(3.0_f32, 6.0_f32);
        let pin_base_r = (2.5_f32 * scale_sqrt).clamp(1.8_f32, 3.6_f32);
        let ref_sz = (11.5_f32 * scale).clamp(7.5_f32, 16.0_f32);
        let val_sz = (10.0_f32 * scale).clamp(6.8_f32, 14.0_f32);
        for pc in &scope.layout.components {
            let sr = Rect::from_min_max(to_screen(pc.rect.min), to_screen(pc.rect.max));
            if !sr.expand(48.0_f32).intersects(canvas_rect) {
                continue;
            }
            let Some(comp) = scope.components.get(pc.comp_idx) else {
                continue;
            };
            let is_sel = selection == Some(Selection::Component(pc.comp_idx));
            let is_hov = hovered == Some(Selection::Component(pc.comp_idx));
            let is_found = find_comp.get(pc.comp_idx).copied().unwrap_or(false);
            let touches_highlighted_net = comp
                .pins
                .iter()
                .any(|pin| highlighted_nets.contains(pin.net_idx));
            let dimmed = has_any_selection && !is_sel && !touches_highlighted_net && !is_found;

            let symbol_col = if is_found {
                p.amber
            } else if is_sel {
                p.accent
            } else if is_hov {
                p.blue
            } else if dimmed {
                p.text.gamma_multiply(0.38_f32)
            } else {
                p.text
            };
            let symbol_text_col = if is_found {
                p.amber
            } else if is_sel {
                p.accent
            } else if is_hov {
                p.blue
            } else if dimmed {
                p.muted_subtle()
            } else {
                p.text
            };

            let card_bg = if is_sel {
                p.panel.lerp_to_gamma(p.accent, if dark { 0.18 } else { 0.12 })
            } else if is_found {
                p.panel.lerp_to_gamma(p.amber, if dark { 0.22 } else { 0.16 })
            } else if is_hov {
                p.hover.gamma_multiply(0.72_f32)
            } else if comp.kind == ComponentKind::Subcircuit {
                p.panel
            } else {
                p.panel.gamma_multiply(if dark { 0.52 } else { 0.62 })
            };

            let border_col = if is_found {
                p.amber
            } else if is_sel {
                p.accent
            } else if is_hov {
                p.blue.gamma_multiply(0.8_f32)
            } else if comp.kind == ComponentKind::Subcircuit {
                if dimmed {
                    p.border.gamma_multiply(0.45_f32)
                } else {
                    p.border
                }
            } else {
                p.hairline.gamma_multiply(if dimmed { 0.3 } else { 0.65 })
            };

            // Draw amber/accent halo for found or selected components.
            if is_found || is_sel {
                let halo_col = if is_found {
                    p.amber.gamma_multiply(0.24_f32)
                } else {
                    p.accent.gamma_multiply(0.22_f32)
                };
                painter.rect_filled(sr.expand(4.0_f32), 8, halo_col);
            }

            let rounding = if comp.kind == ComponentKind::Subcircuit {
                6
            } else {
                7
            };
            painter.rect_filled(sr, rounding, card_bg);
            painter.rect_stroke(
                sr,
                rounding,
                Stroke::new(
                    if is_sel || is_found {
                        2.0_f32
                    } else if comp.kind == ComponentKind::Subcircuit {
                        1.4_f32
                    } else {
                        0.85_f32
                    },
                    border_col,
                ),
                StrokeKind::Inside,
            );

            // Draw the custom electrical schematic symbol inside `sr`.
            paint_component_symbol(
                painter,
                galleys,
                comp,
                pc,
                sr,
                to_screen,
                scale,
                scale_sqrt,
                symbol_col,
                symbol_text_col,
                p,
                dark,
                dimmed,
            );

            // Draw pin terminal dots (highlighting pins belonging to active/found nets).
            for pp in &pc.pins {
                let sp = to_screen(pp.pos);
                if !pin_cull_rect.contains(sp) {
                    continue;
                }
                let pin_on_focus = highlighted_nets.contains(pp.net_idx);
                let pin_on_find = find_net.get(pp.net_idx).copied().unwrap_or(false);
                let pin_r = if pin_on_focus || pin_on_find {
                    pin_focus_r
                } else {
                    pin_base_r
                };
                let pin_col = if pin_on_find {
                    p.amber
                } else if pin_on_focus {
                    p.accent
                } else {
                    symbol_col
                };
                painter.circle_filled(sp, pin_r, pin_col);
                if pin_on_focus || pin_on_find {
                    painter.circle_stroke(
                        sp,
                        pin_r + 2.5_f32,
                        Stroke::new(1.2_f32, pin_col.gamma_multiply(0.65_f32)),
                    );
                }
            }

            // Refdes & Value labels (outside or neatly positioned around the symbol).
            if scale >= 0.34_f32 && comp.kind != ComponentKind::Subcircuit {
                let ref_visible =
                    sr.top() - 3.0_f32 >= canvas_rect.top() && sr.top() - 32.0_f32 <= canvas_rect.bottom();
                if ref_visible {
                    let ref_col = if is_found {
                        p.ink_on(p.amber, p.canvas)
                    } else if is_sel {
                        p.ink_on(p.accent, p.canvas)
                    } else if dimmed {
                        p.muted
                    } else {
                        p.ink_on(p.text, p.canvas)
                    };
                    let ref_galley = galleys.layout_mono(painter, &comp.refdes, ref_sz);
                    let ref_pos = Pos2::new(
                        sr.center().x - ref_galley.size().x * 0.5_f32,
                        sr.top() - ref_galley.size().y - 3.0_f32,
                    );
                    painter.galley(ref_pos, ref_galley, ref_col);
                }

                if !comp.value.is_empty()
                    && scale >= 0.44_f32
                    && sr.bottom() + 3.0_f32 <= canvas_rect.bottom()
                    && sr.bottom() + 32.0_f32 >= canvas_rect.top()
                {
                    let val_col = if dimmed {
                        p.muted_subtle()
                    } else {
                        p.muted
                    };
                    let val_text = truncate_chars_cow(&comp.value, 18);
                    let val_galley = galleys.layout_mono(painter, &val_text, val_sz);
                    let val_pos = Pos2::new(
                        sr.center().x - val_galley.size().x * 0.5_f32,
                        sr.bottom() + 3.0_f32,
                    );
                    painter.galley(val_pos, val_galley, val_col);
                }
            }
        }
    }

    fn show_floating_title_pill(
        &mut self,
        ui: &mut Ui,
        canvas_rect: Rect,
        p: theme::Palette,
        dark: bool,
    ) {
        let scope_count = self.netlist.scopes.len();
        if scope_count <= 1 {
            self.last_title_rect = None;
            return;
        }
        let pill_max_w = (canvas_rect.width() - 308.0_f32).clamp(180.0_f32, 560.0_f32);
        let pill_max_h = 52.0_f32;
        let pill_rect = Rect::from_min_size(
            canvas_rect.left_top() + Vec2::new(12.0_f32, 10.0_f32),
            Vec2::new(pill_max_w, pill_max_h),
        );
        let bg = floating_glass_bg(p, dark);
        let mut next_scope = self.netlist.active_scope;
        let title_max_chars = ((pill_max_w - 190.0_f32) / 7.0_f32)
            .floor()
            .clamp(18.0_f32, 36.0_f32) as usize;
        let title_display = truncate_chars_cow(&self.netlist.title, title_max_chars);
        let title_truncated = matches!(title_display, Cow::Owned(_));

        let inner_resp = ui.scope_builder(
            UiBuilder::new()
                .id_salt("spice-floating-title")
                .max_rect(pill_rect)
                .layout(egui::Layout::top_down(Align::Min)),
            |ui| {
                egui::Frame::new()
                    .fill(bg)
                    .stroke(Stroke::new(1.0_f32, p.border))
                    .corner_radius(7)
                    .inner_margin(egui::Margin::symmetric(10, 4))
                    .show(ui, |ui| {
                        let draw_title = |ui: &mut Ui| {
                            let resp = ui.add(
                                egui::Label::new(
                                    design::semibold(title_display.as_ref(), 12.0_f32)
                                        .color(p.ink_on(p.text, bg)),
                                )
                                .wrap_mode(egui::TextWrapMode::Extend)
                                .selectable(false),
                            );
                            if title_truncated {
                                resp.on_hover_text(&self.netlist.title);
                            }
                        };

                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = Vec2::new(6.0_f32, 2.0_f32);
                            draw_title(ui);
                            ui.separator();
                            for (si, scope) in self.netlist.scopes.iter().enumerate() {
                                let active = si == next_scope;
                                let sname = truncate_chars_cow(&scope.name, 16);
                                let scope_rt = if active {
                                    design::mono_bold(sname.as_ref(), 10.5_f32)
                                        .color(p.ink_on(p.accent, bg))
                                } else {
                                    RichText::new(sname.as_ref())
                                        .monospace()
                                        .size(10.5_f32)
                                        .color(p.muted)
                                };
                                if ui
                                    .add(
                                        egui::Button::new(scope_rt)
                                            .small()
                                            .selected(active),
                                    )
                                    .clicked()
                                {
                                    next_scope = si;
                                }
                            }
                        });
                    })
                    .response
                    .rect
            },
        );
        self.last_title_rect = Some(inner_resp.inner);
        self.switch_scope(next_scope);
    }

    fn show_floating_inspector_or_nets(
        &mut self,
        ui: &mut Ui,
        canvas_rect: Rect,
        p: theme::Palette,
        dark: bool,
        actions: &mut Vec<ShellAction>,
    ) {
        if self.selection.is_none() && !self.show_nets_drawer {
            self.last_inspector_rect = None;
            return;
        }

        let safe = super::super::shell::hud_safe_zones(ui.ctx());
        let top_y = canvas_rect.top() + 12.0_f32 + safe.top_right_inset;
        let card_w = 276.0_f32.min((canvas_rect.width() - 24.0_f32).max(160.0_f32));
        let card_max_h = (canvas_rect.bottom() - top_y - 68.0_f32).max(140.0_f32);
        let card_rect = Rect::from_min_size(
            Pos2::new(canvas_rect.right() - card_w - 12.0_f32, top_y),
            Vec2::new(card_w, card_max_h),
        );

        let mut next_selection = self.selection;
        let mut next_show_nets = self.show_nets_drawer;
        let mut copy_req: Option<(String, String)> = None;
        let bg = floating_glass_bg(p, dark);

        let frame_rect = ui
            .scope_builder(
                UiBuilder::new()
                    .id_salt("spice-floating-inspector")
                    .max_rect(card_rect)
                    .layout(egui::Layout::top_down(Align::Min)),
                |ui| {
                    let frame = egui::Frame::new()
                        .fill(bg)
                        .stroke(Stroke::new(1.0_f32, p.border))
                        .corner_radius(8)
                        .inner_margin(egui::Margin::same(10))
                        .show(ui, |ui| {
                            ui.set_width((card_w - 22.0_f32).max(120.0_f32));
                            let scope = self.active_scope();

                            match self.selection {
                                Some(Selection::Component(ci)) => {
                                    let Some(comp) = scope.components.get(ci) else {
                                        next_selection = None;
                                        return;
                                    };
                                    egui::Sides::new().height(22.0_f32).show(
                                        ui,
                                        |ui| {
                                            ui.label(
                                                design::mono_bold(&comp.refdes, 14.0_f32)
                                                    .color(p.ink_on(p.text, bg)),
                                            );
                                            spice_pill(ui, comp.kind.display_type(), p.accent, p);
                                        },
                                        |ui| {
                                            if ui.small_button("×").on_hover_text("Close").clicked()
                                            {
                                                next_selection = None;
                                            }
                                        },
                                    );
                                    ui.add_space(4.0_f32);
                                    ui.horizontal_wrapped(|ui| {
                                        ui.label(
                                            RichText::new("Value / Model:")
                                                .size(11.5_f32)
                                                .color(p.muted),
                                        );
                                        ui.label(
                                            design::mono_bold(&comp.value, 12.0_f32)
                                                .color(p.ink_on(p.text, bg)),
                                        );
                                    });
                                    if let Some(mref) = &comp.model_ref {
                                        if let Some(model) = self
                                            .netlist
                                            .models
                                            .iter()
                                            .find(|m| m.name.eq_ignore_ascii_case(mref))
                                        {
                                            ui.add_space(2.0_f32);
                                            ui.label(
                                                RichText::new(format!(
                                                    ".model {} {} {}",
                                                    model.name,
                                                    model.kind,
                                                    truncate_chars(&model.params, 64)
                                                ))
                                                .monospace()
                                                .size(10.5_f32)
                                                .color(p.ink_on(p.teal, bg)),
                                            );
                                        }
                                    }
                                    if !comp.extra_params.is_empty() {
                                        ui.add_space(2.0_f32);
                                        ui.label(
                                            RichText::new(truncate_chars(
                                                &comp.extra_params.join("  "),
                                                80,
                                            ))
                                            .monospace()
                                            .size(10.5_f32)
                                            .color(p.muted),
                                        );
                                    }

                                    ui.separator();
                                    ui.label(
                                        design::semibold(
                                            format!("Connected Nodes ({})", comp.pins.len()),
                                            11.5_f32,
                                        )
                                        .color(p.ink_on(p.blue, bg)),
                                    );
                                    ui.add_space(2.0_f32);
                                    egui::ScrollArea::vertical()
                                        .id_salt(("spice-comp-pins", ci))
                                        .max_height((card_max_h - 170.0_f32).max(60.0_f32))
                                        .show(ui, |ui| {
                                            for pin in &comp.pins {
                                                if let Some(net) = scope.nets.get(pin.net_idx) {
                                                    let n_col = net_base_color(net.kind, p);
                                                    let btn_text = format!(
                                                        "{}  →  {}  ({})",
                                                        pin.pin_label,
                                                        net.name,
                                                        net.pins.len()
                                                    );
                                                    if ui
                                                        .add(
                                                            egui::Button::new(
                                                                RichText::new(btn_text)
                                                                    .monospace()
                                                                    .size(11.5_f32)
                                                                    .color(p.ink_on(n_col, bg)),
                                                            )
                                                            .small(),
                                                        )
                                                        .on_hover_text(
                                                            "Click to highlight entire net",
                                                        )
                                                        .clicked()
                                                    {
                                                        next_selection =
                                                            Some(Selection::Net(pin.net_idx));
                                                    }
                                                }
                                            }
                                            // Show magnetic couplings referencing this inductor.
                                            for (ki, k) in scope.couplings.iter().enumerate() {
                                                if k.comp_indices.contains(&ci) {
                                                    ui.add_space(4.0_f32);
                                                    let label = format!(
                                                        "⚡ {} ({}) k={}",
                                                        k.refdes,
                                                        k.inductors.join(" ↔ "),
                                                        k.k_value
                                                    );
                                                    if ui.small_button(label).clicked() {
                                                        next_selection =
                                                            Some(Selection::Coupling(ki));
                                                    }
                                                }
                                            }
                                        });

                                    ui.separator();
                                    ui.label(
                                        RichText::new(truncate_chars(&comp.raw_line, 76))
                                            .monospace()
                                            .size(10.0_f32)
                                            .color(p.muted),
                                    );
                                    ui.add_space(2.0_f32);
                                    if ui.small_button("Copy SPICE line").clicked() {
                                        copy_req = Some((
                                            comp.raw_line.clone(),
                                            format!("Copied {}", comp.refdes),
                                        ));
                                    }
                                }
                                Some(Selection::Net(ni)) => {
                                    let Some(net) = scope.nets.get(ni) else {
                                        next_selection = None;
                                        return;
                                    };
                                    let n_col = net_base_color(net.kind, p);
                                    egui::Sides::new().height(22.0_f32).show(
                                        ui,
                                        |ui| {
                                            ui.label(
                                                design::mono_bold(&net.name, 14.0_f32)
                                                    .color(p.ink_on(n_col, bg)),
                                            );
                                            spice_pill(ui, net.kind.label(), n_col, p);
                                        },
                                        |ui| {
                                            if ui.small_button("×").on_hover_text("Close").clicked()
                                            {
                                                next_selection = None;
                                            }
                                        },
                                    );
                                    ui.separator();
                                    ui.label(
                                        design::semibold(
                                            format!("Connected Pins ({})", net.pins.len()),
                                            11.5_f32,
                                        )
                                        .color(p.ink_on(p.accent, bg)),
                                    );
                                    ui.add_space(2.0_f32);
                                    egui::ScrollArea::vertical()
                                        .id_salt(("spice-net-pins", ni))
                                        .max_height((card_max_h - 110.0_f32).max(60.0_f32))
                                        .show(ui, |ui| {
                                            for &(ci, pi) in &net.pins {
                                                if let Some(comp) = scope.components.get(ci) {
                                                    let pl = comp
                                                        .pins
                                                        .get(pi)
                                                        .map(|pin| pin.pin_label.as_str())
                                                        .unwrap_or("?");
                                                    let row = format!(
                                                        "{}.{}  ·  {}",
                                                        comp.refdes,
                                                        pl,
                                                        truncate_chars(&comp.value, 16)
                                                    );
                                                    if ui
                                                        .add(
                                                            egui::Button::new(
                                                                RichText::new(row)
                                                                    .monospace()
                                                                    .size(11.5_f32)
                                                                    .color(p.ink_on(p.text, bg)),
                                                            )
                                                            .small(),
                                                        )
                                                        .clicked()
                                                    {
                                                        next_selection =
                                                            Some(Selection::Component(ci));
                                                    }
                                                }
                                            }
                                        });
                                }
                                Some(Selection::Coupling(ki)) => {
                                    let Some(k) = scope.couplings.get(ki) else {
                                        next_selection = None;
                                        return;
                                    };
                                    egui::Sides::new().height(22.0_f32).show(
                                        ui,
                                        |ui| {
                                            ui.label(
                                                design::mono_bold(&k.refdes, 14.0_f32)
                                                    .color(p.ink_on(p.teal, bg)),
                                            );
                                            spice_pill(ui, "Transformer", p.teal, p);
                                        },
                                        |ui| {
                                            if ui.small_button("×").on_hover_text("Close").clicked()
                                            {
                                                next_selection = None;
                                            }
                                        },
                                    );
                                    ui.add_space(4.0_f32);
                                    ui.label(
                                        RichText::new(format!("Coupling factor  k = {}", k.k_value))
                                            .monospace()
                                            .size(12.0_f32)
                                            .color(p.ink_on(p.text, bg)),
                                    );
                                    ui.separator();
                                    ui.label(
                                        design::semibold("Coupled Inductors", 11.5_f32)
                                            .color(p.ink_on(p.accent, bg)),
                                    );
                                    for &ci in &k.comp_indices {
                                        if let Some(comp) = scope.components.get(ci) {
                                            let row = format!("{}  ·  {}", comp.refdes, comp.value);
                                            if ui.small_button(row).clicked() {
                                                next_selection = Some(Selection::Component(ci));
                                            }
                                        }
                                    }
                                    ui.separator();
                                    ui.label(
                                        RichText::new(truncate_chars(&k.raw_line, 76))
                                            .monospace()
                                            .size(10.0_f32)
                                            .color(p.muted),
                                    );
                                }
                                None => {
                                    // Nets Directory drawer toggled from HUD.
                                    egui::Sides::new().height(22.0_f32).show(
                                        ui,
                                        |ui| {
                                            ui.label(
                                                design::semibold(
                                                    format!(
                                                        "Electrical Nets ({})",
                                                        scope.nets.len()
                                                    ),
                                                    13.0_f32,
                                                )
                                                .color(p.ink_on(p.text, bg)),
                                            );
                                        },
                                        |ui| {
                                            if ui.small_button("×").on_hover_text("Close").clicked()
                                            {
                                                next_show_nets = false;
                                            }
                                        },
                                    );
                                    ui.separator();
                                    egui::ScrollArea::vertical()
                                        .id_salt("spice-nets-drawer-scroll")
                                        .max_height((card_max_h - 68.0_f32).max(80.0_f32))
                                        .show(ui, |ui| {
                                            for &ni in &scope.sorted_net_indices {
                                                let net = &scope.nets[ni];
                                                let n_col = net_base_color(net.kind, p);
                                                let row = format!(
                                                    "{}  ({} pin{})",
                                                    net.name,
                                                    net.pins.len(),
                                                    if net.pins.len() == 1 { "" } else { "s" }
                                                );
                                                if ui
                                                    .add(
                                                        egui::Button::new(
                                                            RichText::new(row)
                                                                .monospace()
                                                                .size(11.5_f32)
                                                                .color(p.ink_on(n_col, bg)),
                                                        )
                                                        .small(),
                                                    )
                                                    .clicked()
                                                {
                                                    next_selection = Some(Selection::Net(ni));
                                                }
                                            }
                                        });
                                }
                            }
                        });
                    design::specimen_card_chrome(
                        ui.painter(),
                        frame.response.rect,
                        8.0_f32,
                        Some(p.accent),
                        p,
                        dark,
                    );
                    frame.response.rect
                },
            )
            .inner;

        self.last_inspector_rect = Some(frame_rect);
        self.selection = next_selection;
        self.show_nets_drawer = next_show_nets;

        if let Some((text, toast)) = copy_req {
            ui.ctx().copy_text(text.clone());
            actions.push(ShellAction::CopyText(text));
            actions.push(ShellAction::Toast(toast));
        }
    }

    fn show_floating_bottom_hud(
        &mut self,
        ui: &mut Ui,
        canvas_rect: Rect,
        bounds: Rect,
        p: theme::Palette,
        dark: bool,
    ) {
        let safe = super::super::shell::hud_safe_zones(ui.ctx());
        let br_reserve = if safe.bottom_right_width > 0.0_f32 {
            safe.bottom_right_width + 8.0_f32
        } else {
            0.0_f32
        };
        let hud_h = 34.0_f32;
        let full_avail_w = (canvas_rect.width() - 24.0_f32).max(160.0_f32);
        let est_w = self
            .last_hud_rect
            .map(|r| r.width())
            .unwrap_or(320.0_f32)
            .min(full_avail_w);
        let left_bound = canvas_rect.left() + 12.0_f32;
        let bottom_row_right = canvas_rect.right() - 12.0_f32 - br_reserve;
        let fits_same_row = left_bound + est_w <= bottom_row_right + 1.0_f32;
        let (hud_left, hud_top, hud_max_w) = if fits_same_row {
            let max_w = (bottom_row_right - left_bound).clamp(160.0_f32, 640.0_f32);
            if canvas_rect.center().x + est_w * 0.5_f32 <= bottom_row_right + 1.0_f32 {
                let half_clear =
                    (bottom_row_right - canvas_rect.center().x).max(est_w * 0.5_f32);
                let sym_w = (half_clear * 2.0_f32).min(max_w);
                (
                    canvas_rect.center().x - sym_w * 0.5_f32,
                    canvas_rect.bottom() - hud_h - 12.0_f32,
                    sym_w,
                )
            } else {
                let clamped_left = (bottom_row_right - est_w).max(left_bound);
                (
                    clamped_left,
                    canvas_rect.bottom() - hud_h - 12.0_f32,
                    (bottom_row_right - clamped_left).max(160.0_f32),
                )
            }
        } else {
            let max_w = full_avail_w.min(640.0_f32);
            let lifted_bottom = if safe.bottom_right_height > 0.0_f32 {
                canvas_rect.bottom() - 12.0_f32 - safe.bottom_right_height - 6.0_f32
            } else {
                canvas_rect.bottom() - 12.0_f32
            };
            (
                canvas_rect.center().x - max_w * 0.5_f32,
                (lifted_bottom - hud_h).max(canvas_rect.top() + 12.0_f32),
                max_w,
            )
        };
        let hud_anchor = Rect::from_min_size(
            Pos2::new(hud_left, hud_top),
            Vec2::new(hud_max_w, hud_h),
        );

        let bg = floating_glass_bg(p, dark);
        let zoom_pct = (self.zoom * 100.0_f32).round() as i32;
        let net_count = self.active_scope().nets.len();
        let hud_sim_badges = &self.hud_sim_badges;
        let hud_param_label = &self.hud_param_label;
        let hud_param_tip = &self.hud_param_tip;
        let zoom = &mut self.zoom;
        let pan = &mut self.pan;
        let show_nets_drawer = &mut self.show_nets_drawer;
        let selection = &mut self.selection;

        let hud_rect = ui
            .scope_builder(
                UiBuilder::new()
                    .id_salt("spice-floating-hud")
                    .max_rect(hud_anchor)
                    .layout(egui::Layout::top_down(Align::Center)),
                |ui| {
                    egui::Frame::new()
                        .fill(bg)
                        .stroke(Stroke::new(1.0_f32, p.border))
                        .corner_radius(8)
                        .inner_margin(egui::Margin::symmetric(10, 4))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 6.0_f32;
                                if ui
                                    .small_button("−")
                                    .on_hover_text("Zoom out (-)")
                                    .clicked()
                                {
                                    *zoom = (*zoom / 1.2_f32).clamp(MIN_ZOOM, MAX_ZOOM);
                                }
                                if ui
                                    .add(
                                        egui::Button::new(
                                            design::mono_bold(format!("{zoom_pct}%"), 11.5_f32)
                                                .color(p.ink_on(p.text, bg)),
                                        )
                                        .small(),
                                    )
                                    .on_hover_text("Reset zoom to 100%")
                                    .clicked()
                                {
                                    *zoom = 1.0_f32;
                                    *pan = fit_safe_viewport(canvas_rect).center()
                                        - canvas_rect.center();
                                }
                                if ui
                                    .small_button("+")
                                    .on_hover_text("Zoom in (+)")
                                    .clicked()
                                {
                                    *zoom = (*zoom * 1.2_f32).clamp(MIN_ZOOM, MAX_ZOOM);
                                }
                                if ui
                                    .small_button("Fit")
                                    .on_hover_text("Fit entire circuit to canvas (0)")
                                    .clicked()
                                {
                                    let (fit_zoom, fit_pan) = compute_fit_view(canvas_rect, bounds);
                                    *zoom = fit_zoom;
                                    *pan = fit_pan;
                                }

                                ui.separator();

                                let nets_active = *show_nets_drawer
                                    || matches!(*selection, Some(Selection::Net(_)));
                                let nets_rt = if nets_active {
                                    design::semibold(format!("Nets ({net_count})"), 11.5_f32)
                                        .color(p.ink_on(p.accent, bg))
                                } else {
                                    design::medium(format!("Nets ({net_count})"), 11.5_f32)
                                        .color(p.ink_on(p.text, bg))
                                };
                                if ui
                                    .add(
                                        egui::Button::new(nets_rt)
                                            .small()
                                            .selected(nets_active),
                                    )
                                    .on_hover_text("Toggle electrical nets directory")
                                    .clicked()
                                {
                                    if *show_nets_drawer && selection.is_none() {
                                        *show_nets_drawer = false;
                                    } else {
                                        *selection = None;
                                        *show_nets_drawer = true;
                                    }
                                }

                                if !hud_sim_badges.is_empty() {
                                    ui.separator();
                                    for (kind, tip) in hud_sim_badges {
                                        let tone = match kind {
                                            SimKind::Tran => p.teal,
                                            SimKind::Ac => p.purple,
                                            SimKind::Dc => p.blue,
                                            SimKind::Op => p.green,
                                            SimKind::Meas => p.amber,
                                        };
                                        let badge_resp = spice_pill_resp(ui, kind.badge(), tone, p);
                                        badge_resp.on_hover_text(tip.as_str());
                                    }
                                } else if !hud_param_label.is_empty() {
                                    ui.separator();
                                    let resp =
                                        spice_pill_resp(ui, hud_param_label.as_str(), p.amber, p);
                                    resp.on_hover_text(hud_param_tip.as_str());
                                }
                            });
                        })
                        .response
                        .rect
                },
            )
            .inner;

        self.last_hud_rect = Some(hud_rect);
    }
}

// ============================================================================
// Hit Testing & Geometry Utilities
// ============================================================================

fn hit_test_schematic(scope: &SpiceScope, world_pos: Pos2, scale: f32) -> Option<Selection> {
    let pad = (6.0_f32 / scale.max(0.2_f32)).clamp(3.0_f32, 16.0_f32);

    // 1. Components first (direct box hit).
    let comp_pad = pad * 0.5_f32;
    for pc in &scope.layout.components {
        if pc.rect.expand(comp_pad).contains(world_pos) {
            return Some(Selection::Component(pc.comp_idx));
        }
    }

    // 2. Transformer coupling arcs & badges.
    let wire_tol = (8.0_f32 / scale.max(0.2_f32)).clamp(5.0_f32, 22.0_f32);
    let wire_tol_sq = wire_tol * wire_tol;
    let badge_tol_sq = (wire_tol * 2.4_f32) * (wire_tol * 2.4_f32);
    let coupling_bbox_pad = wire_tol * 2.5_f32;
    for kc in &scope.layout.couplings {
        if !kc.bounds.expand(coupling_bbox_pad).contains(world_pos) {
            continue;
        }
        if kc.badge_pos.distance_sq(world_pos) <= badge_tol_sq {
            return Some(Selection::Coupling(kc.coupling_idx));
        }
        let pts = sample_quadratic_bezier_array::<15>(kc.from_pos, kc.control_pos, kc.to_pos);
        for seg in pts.windows(2) {
            if dist_sq_point_to_segment(world_pos, seg[0], seg[1]) <= wire_tol_sq {
                return Some(Selection::Coupling(kc.coupling_idx));
            }
        }
    }

    // 3. Electrical nets (wires, bus bars, rail stubs, label badges).
    let net_bbox_pad = wire_tol * 2.0_f32;
    let mut best_net: Option<(usize, f32)> = None;
    for rn in &scope.layout.nets {
        let Some(rn_bounds) = rn.bounds else {
            continue;
        };
        if !rn_bounds.expand(net_bbox_pad).contains(world_pos) {
            continue;
        }
        let mut min_d_sq = f32::INFINITY;
        if let Some([a, b]) = rn.rail_bar {
            min_d_sq = min_d_sq.min(dist_sq_point_to_segment(world_pos, a, b));
        }
        for &[a, b] in &rn.segments {
            min_d_sq = min_d_sq.min(dist_sq_point_to_segment(world_pos, a, b));
        }
        for stub in &rn.stubs {
            min_d_sq = min_d_sq.min(dist_sq_point_to_segment(
                world_pos,
                stub.pin_pos,
                stub.end_pos,
            ));
        }
        if let Some(lp) = rn.label_pos {
            min_d_sq = min_d_sq.min(lp.distance_sq(world_pos) * 0.36_f32);
        }
        if min_d_sq <= wire_tol_sq && best_net.is_none_or(|(_, d_sq)| min_d_sq < d_sq) {
            best_net = Some((rn.net_idx, min_d_sq));
        }
    }
    best_net.map(|(ni, _)| Selection::Net(ni))
}

fn sample_quadratic_bezier_array<const N: usize>(p0: Pos2, p1: Pos2, p2: Pos2) -> [Pos2; N] {
    let mut out = [Pos2::ZERO; N];
    let denom = N.saturating_sub(1).max(1) as f32;
    for (i, slot) in out.iter_mut().enumerate() {
        let t = i as f32 / denom;
        let omt = 1.0_f32 - t;
        *slot = Pos2::new(
            omt * omt * p0.x + 2.0_f32 * omt * t * p1.x + t * t * p2.x,
            omt * omt * p0.y + 2.0_f32 * omt * t * p1.y + t * t * p2.y,
        );
    }
    out
}

fn paint_dot_grid(
    painter: &egui::Painter,
    rect: Rect,
    origin: Pos2,
    spacing: f32,
    p: theme::Palette,
) {
    let dot_col = p.hairline.gamma_multiply(0.85_f32);
    let x0 = ((rect.left() - origin.x) / spacing).floor() as i32;
    let x1 = ((rect.right() - origin.x) / spacing).ceil() as i32;
    let y0 = ((rect.top() - origin.y) / spacing).floor() as i32;
    let y1 = ((rect.bottom() - origin.y) / spacing).ceil() as i32;
    if i64::from((x1 - x0).abs()).saturating_mul(i64::from((y1 - y0).abs())) > 3600 {
        return;
    }
    let cap = usize::try_from((x1 - x0 + 1).max(0))
        .unwrap_or(0)
        .saturating_mul(usize::try_from((y1 - y0 + 1).max(0)).unwrap_or(0))
        .min(4096);
    let mut shapes = Vec::with_capacity(cap);
    for iy in y0..=y1 {
        let y = origin.y + iy as f32 * spacing;
        if y < rect.top() || y > rect.bottom() {
            continue;
        }
        for ix in x0..=x1 {
            let x = origin.x + ix as f32 * spacing;
            if x < rect.left() || x > rect.right() {
                continue;
            }
            shapes.push(Shape::circle_filled(Pos2::new(x, y), 1.0_f32, dot_col));
        }
    }
    if !shapes.is_empty() {
        painter.extend(shapes);
    }
}

fn segment_near_rect(a: Pos2, b: Pos2, rect: Rect) -> bool {
    let seg_rect = Rect::from_two_pos(a, b).expand(12.0_f32);
    seg_rect.intersects(rect)
}

fn fit_safe_viewport(viewport: Rect) -> Rect {
    let side = FIT_SAFE_SIDE_INSET.min(((viewport.width() - 40.0_f32).max(0.0_f32)) * 0.5_f32);
    let avail_h = viewport.height();
    let (top, bottom) = if avail_h >= FIT_SAFE_TOP_INSET + FIT_SAFE_BOTTOM_INSET + 40.0_f32 {
        (FIT_SAFE_TOP_INSET, FIT_SAFE_BOTTOM_INSET)
    } else {
        let spare = (avail_h - 40.0_f32).max(0.0_f32);
        let top_ratio = FIT_SAFE_TOP_INSET / (FIT_SAFE_TOP_INSET + FIT_SAFE_BOTTOM_INSET);
        (spare * top_ratio, spare * (1.0_f32 - top_ratio))
    };
    Rect::from_min_max(
        Pos2::new(viewport.left() + side, viewport.top() + top),
        Pos2::new(viewport.right() - side, viewport.bottom() - bottom),
    )
}

fn compute_fit_view(viewport: Rect, bounds: Rect) -> (f32, Vec2) {
    let safe = fit_safe_viewport(viewport);
    let pad_w = safe.width().max(40.0_f32);
    let pad_h = safe.height().max(40.0_f32);
    let zoom = (pad_w / bounds.width().max(1.0_f32))
        .min(pad_h / bounds.height().max(1.0_f32))
        .clamp(MIN_ZOOM, 1.35_f32);
    let pan = safe.center() - viewport.center();
    (zoom, pan)
}

fn net_base_color(kind: NetKind, p: theme::Palette) -> Color32 {
    match kind {
        NetKind::Ground => p.green,
        NetKind::Supply => p.coral,
        NetKind::InputRail => p.blue,
        NetKind::OutputRail => p.purple,
        NetKind::Signal => p.muted,
    }
}

fn spice_pill(ui: &mut Ui, text: &str, color: Color32, p: theme::Palette) {
    let _ = spice_pill_resp(ui, text, color, p);
}

fn spice_pill_resp(ui: &mut Ui, text: &str, color: Color32, p: theme::Palette) -> egui::Response {
    let ink = p.ink_on(color, p.plinth);
    egui::Frame::new()
        .fill(p.plinth)
        .stroke(Stroke::new(0.75_f32, p.hairline))
        .corner_radius(5)
        .inner_margin(egui::Margin::symmetric(6, 1))
        .show(ui, |ui| {
            ui.add(
                egui::Label::new(design::mono_bold(text, 11.0_f32).color(ink))
                    .wrap_mode(egui::TextWrapMode::Extend)
                    .selectable(false),
            )
        })
        .response
}
