//! Pure-Rust interactive SPICE circuit topology parser, schematic layout engine,
//! and vector schematic canvas.
//!
//! Parses SPICE netlists (continuation `+` lines, `*` / `;` comments, `.subckt`,
//! `.model`, `.tran`/`.ac`/`.dc`/`.op`/`.param`/`.meas`, and elements `R C L D Q M J
//! V I E F G H K X S W`), builds a node-connectivity graph with ground and supply
//! rail classification, computes a clean left-to-right signal-flow schematic layout,
//! and renders electrical symbols interactively with `egui::Painter`.

use super::{
    FileProbe, FileRenderer, MetadataChip, RenderInput, RenderProfile, RenderedView,
    RendererDescriptor, RendererGroup, RendererRegistry, ShellAction, ViewCapabilities,
    ViewCommand,
};
use crate::desktop::{design, theme};
use eframe::egui::{
    self, Align, Color32, CornerRadius, CursorIcon, FontId, Pos2, Rect, RichText, Sense, Shape,
    Stroke, StrokeKind, Ui, UiBuilder, Vec2,
};
use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::f32::consts::PI;
use std::fmt::Write as _;
use std::sync::{Arc, OnceLock};

const MAX_SPICE_BYTES: u64 = 4 * 1024 * 1024;
const MAX_SPICE_GALLEYS: usize = 1024;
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

/// Register `SpiceCircuitRenderer` into the given `RendererRegistry`.
pub fn register(registry: &mut RendererRegistry) {
    registry.register(Arc::new(SpiceCircuitRenderer::new()));
}

// ============================================================================
// SPICE IR
// ============================================================================

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SourceWaveform {
    Dc,
    Sin,
    Pulse,
    Ac,
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ComponentKind {
    Resistor,
    Capacitor,
    Inductor,
    Diode,
    Bjt { is_pnp: bool },
    Mosfet { is_pmos: bool },
    Jfet { is_pjfet: bool },
    VoltageSource(SourceWaveform),
    CurrentSource(SourceWaveform),
    ControlledVoltage { current_sensed: bool },
    ControlledCurrent { current_sensed: bool },
    Subcircuit,
    Switch { current_controlled: bool },
}

impl ComponentKind {
    fn display_type(self) -> &'static str {
        match self {
            Self::Resistor => "Resistor",
            Self::Capacitor => "Capacitor",
            Self::Inductor => "Inductor",
            Self::Diode => "Diode",
            Self::Bjt { is_pnp: false } => "NPN BJT",
            Self::Bjt { is_pnp: true } => "PNP BJT",
            Self::Mosfet { is_pmos: false } => "NMOS FET",
            Self::Mosfet { is_pmos: true } => "PMOS FET",
            Self::Jfet { is_pjfet: false } => "N-JFET",
            Self::Jfet { is_pjfet: true } => "P-JFET",
            Self::VoltageSource(_) => "Voltage Source",
            Self::CurrentSource(_) => "Current Source",
            Self::ControlledVoltage {
                current_sensed: false,
            } => "VCVS (E)",
            Self::ControlledVoltage {
                current_sensed: true,
            } => "CCVS (H)",
            Self::ControlledCurrent {
                current_sensed: false,
            } => "VCCS (G)",
            Self::ControlledCurrent {
                current_sensed: true,
            } => "CCCS (F)",
            Self::Subcircuit => "Subcircuit IC",
            Self::Switch {
                current_controlled: false,
            } => "V-Switch (S)",
            Self::Switch {
                current_controlled: true,
            } => "I-Switch (W)",
        }
    }

    fn is_independent_source(self) -> bool {
        matches!(self, Self::VoltageSource(_) | Self::CurrentSource(_))
    }

    fn is_passive_two_pin(self) -> bool {
        matches!(
            self,
            Self::Resistor | Self::Capacitor | Self::Inductor | Self::Diode
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NetKind {
    Ground,
    Supply,
    InputRail,
    OutputRail,
    Signal,
}

impl NetKind {
    fn label(self) -> &'static str {
        match self {
            Self::Ground => "Ground Rail",
            Self::Supply => "Supply Rail",
            Self::InputRail => "Input Rail",
            Self::OutputRail => "Output Rail",
            Self::Signal => "Signal Net",
        }
    }

    fn is_bus_rail(self) -> bool {
        matches!(self, Self::Ground | Self::Supply)
    }
}

#[derive(Clone, Debug)]
struct PinConnection {
    pin_label: String,
    net_idx: usize,
}

#[derive(Clone, Debug)]
struct SpiceComponent {
    refdes: String,
    kind: ComponentKind,
    pins: Vec<PinConnection>,
    value: String,
    model_ref: Option<String>,
    extra_params: Vec<String>,
    raw_line: String,
}

#[derive(Clone, Debug)]
struct SpiceCoupling {
    refdes: String,
    inductors: Vec<String>,
    comp_indices: Vec<usize>,
    k_value: String,
    badge_label: String,
    raw_line: String,
}

#[derive(Clone, Debug)]
struct SpiceNet {
    key: String,
    name: String,
    rail_label: String,
    kind: NetKind,
    pins: Vec<(usize, usize)>,
}

#[derive(Clone, Debug)]
struct SpiceModel {
    name: String,
    kind: String,
    params: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SimKind {
    Tran,
    Ac,
    Dc,
    Op,
    Meas,
}

impl SimKind {
    fn badge(self) -> &'static str {
        match self {
            Self::Tran => ".tran",
            Self::Ac => ".ac",
            Self::Dc => ".dc",
            Self::Op => ".op",
            Self::Meas => ".meas",
        }
    }
}

#[derive(Clone, Debug)]
struct SimDirective {
    kind: SimKind,
    raw_line: String,
}

#[derive(Clone, Debug)]
struct SpiceParam {
    name: String,
    value: String,
}

#[derive(Clone, Debug)]
struct SpiceScope {
    name: String,
    ports: Vec<String>,
    components: Vec<SpiceComponent>,
    couplings: Vec<SpiceCoupling>,
    nets: Vec<SpiceNet>,
    sorted_net_indices: Vec<usize>,
    layout: CircuitLayout,
}

#[derive(Clone, Debug)]
struct SpiceNetlist {
    title: String,
    scopes: Vec<SpiceScope>,
    active_scope: usize,
    models: Vec<SpiceModel>,
    sim_directives: Vec<SimDirective>,
    params: Vec<SpiceParam>,
}

// ============================================================================
// Layout Geometry
// ============================================================================

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CompOrientation {
    Horizontal,
    Vertical,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PinSide {
    Left,
    Right,
    Top,
    Bottom,
}

#[derive(Clone, Debug)]
struct PlacedPin {
    pin_idx: usize,
    net_idx: usize,
    pos: Pos2,
    side: PinSide,
}

#[derive(Clone, Debug)]
struct PlacedComponent {
    comp_idx: usize,
    rect: Rect,
    orientation: CompOrientation,
    pins: Vec<PlacedPin>,
    subckt_header: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RailStubKind {
    GroundSymbol,
    SupplyTag,
}

#[derive(Clone, Debug)]
struct RailStub {
    pin_pos: Pos2,
    end_pos: Pos2,
    kind: RailStubKind,
}

#[derive(Clone, Debug)]
struct RoutedNet {
    net_idx: usize,
    segments: Vec<[Pos2; 2]>,
    junctions: Vec<Pos2>,
    stubs: Vec<RailStub>,
    rail_bar: Option<[Pos2; 2]>,
    label_pos: Option<Pos2>,
    bounds: Option<Rect>,
}

#[derive(Clone, Debug)]
struct PlacedCoupling {
    coupling_idx: usize,
    from_pos: Pos2,
    to_pos: Pos2,
    control_pos: Pos2,
    badge_pos: Pos2,
    dot_positions: Vec<Pos2>,
    bounds: Rect,
}

#[derive(Clone, Debug)]
struct CircuitLayout {
    components: Vec<PlacedComponent>,
    nets: Vec<RoutedNet>,
    couplings: Vec<PlacedCoupling>,
    bounds: Rect,
}

// ============================================================================
// SPICE Parser
// ============================================================================

struct ScopeBuilder {
    name: String,
    ports: Vec<String>,
    components: Vec<SpiceComponent>,
    couplings: Vec<SpiceCoupling>,
    net_map: HashMap<String, usize>,
    nets: Vec<SpiceNet>,
}

impl ScopeBuilder {
    fn new(name: impl Into<String>, ports: Vec<String>) -> Self {
        Self {
            name: name.into(),
            ports,
            components: Vec::new(),
            couplings: Vec::new(),
            net_map: HashMap::new(),
            nets: Vec::new(),
        }
    }

    fn intern_net(&mut self, raw_name: &str) -> usize {
        let clean = raw_name.trim();
        let display = if clean.is_empty() { "0" } else { clean };
        let key = normalize_net_key(display);
        if let Some(&idx) = self.net_map.get(&key) {
            return idx;
        }
        let kind = classify_net(&key);
        let rail_label = if kind == NetKind::Ground {
            format!("⏚ {display}")
        } else {
            display.to_owned()
        };
        let idx = self.nets.len();
        self.net_map.insert(key.clone(), idx);
        self.nets.push(SpiceNet {
            key,
            name: display.to_owned(),
            rail_label,
            kind,
            pins: Vec::new(),
        });
        idx
    }

    fn finish(mut self, models: &[SpiceModel], subckt_ports: &HashMap<String, Vec<String>>) -> SpiceScope {
        let model_kinds: HashMap<String, String> = models
            .iter()
            .map(|m| (m.name.to_ascii_uppercase(), m.kind.to_ascii_uppercase()))
            .collect();

        // Refine active device polarity from `.model` definitions and subcircuit pin names.
        for comp in &mut self.components {
            if let Some(mref) = &comp.model_ref {
                let mkey = mref.to_ascii_uppercase();
                if let Some(mkind) = model_kinds.get(&mkey) {
                    match &mut comp.kind {
                        ComponentKind::Bjt { is_pnp } => {
                            if mkind.contains("PNP") {
                                *is_pnp = true;
                            } else if mkind.contains("NPN") {
                                *is_pnp = false;
                            }
                        }
                        ComponentKind::Mosfet { is_pmos } => {
                            if mkind.starts_with("PMOS") || mkind.contains("PMOS") {
                                *is_pmos = true;
                            } else if mkind.starts_with("NMOS") || mkind.contains("NMOS") {
                                *is_pmos = false;
                            }
                        }
                        ComponentKind::Jfet { is_pjfet } => {
                            if mkind.starts_with("PJF") {
                                *is_pjfet = true;
                            } else if mkind.starts_with("NJF") {
                                *is_pjfet = false;
                            }
                        }
                        _ => {}
                    }
                }
                if comp.kind == ComponentKind::Subcircuit {
                    if let Some(ports) = subckt_ports.get(&mkey) {
                        for (pin, port_name) in comp.pins.iter_mut().zip(ports.iter()) {
                            pin.pin_label = port_name.clone();
                        }
                    }
                }
            }
        }

        // Populate net pin lists.
        for (ci, comp) in self.components.iter().enumerate() {
            for (pi, pin) in comp.pins.iter().enumerate() {
                if let Some(net) = self.nets.get_mut(pin.net_idx) {
                    net.pins.push((ci, pi));
                }
            }
        }

        // Resolve K-transformer inductor references.
        let ref_to_idx: HashMap<String, usize> = self
            .components
            .iter()
            .enumerate()
            .map(|(idx, c)| (c.refdes.to_ascii_uppercase(), idx))
            .collect();
        for k in &mut self.couplings {
            k.comp_indices = k
                .inductors
                .iter()
                .filter_map(|name| ref_to_idx.get(&name.to_ascii_uppercase()).copied())
                .collect();
        }

        let mut sorted_net_indices: Vec<usize> = (0..self.nets.len()).collect();
        sorted_net_indices.sort_by(|&a, &b| {
            let rank = |k: NetKind| match k {
                NetKind::Supply => 0u8,
                NetKind::Ground => 1u8,
                NetKind::InputRail => 2u8,
                NetKind::OutputRail => 3u8,
                NetKind::Signal => 4u8,
            };
            rank(self.nets[a].kind)
                .cmp(&rank(self.nets[b].kind))
                .then_with(|| self.nets[a].name.cmp(&self.nets[b].name))
        });

        let mut scope = SpiceScope {
            name: self.name,
            ports: self.ports,
            components: self.components,
            couplings: self.couplings,
            nets: self.nets,
            sorted_net_indices,
            layout: CircuitLayout {
                components: Vec::new(),
                nets: Vec::new(),
                couplings: Vec::new(),
                bounds: Rect::from_min_max(Pos2::ZERO, Pos2::new(600.0, 400.0)),
            },
        };
        scope.layout = compute_circuit_layout(&scope);
        scope
    }
}

fn normalize_net_key(name: &str) -> String {
    let up = name.trim().to_ascii_uppercase();
    if up == "GND" || up == "0V" || up == "0" {
        "0".to_owned()
    } else {
        up
    }
}

fn classify_net(key: &str) -> NetKind {
    if key == "0"
        || key == "GND"
        || key == "VSS"
        || key == "AGND"
        || key == "PGND"
        || key == "DGND"
        || key == "SGND"
        || key == "COM"
        || key == "EARTH"
        || key.starts_with("GND_")
        || key.starts_with("VSS_")
        || key.starts_with("AGND")
        || key.starts_with("PGND")
    {
        return NetKind::Ground;
    }
    if key == "VIN" || key == "V_IN" || key == "SIG_IN" {
        return NetKind::InputRail;
    }
    if key == "VOUT" || key == "V_OUT" || key == "SIG_OUT" {
        return NetKind::OutputRail;
    }
    if matches!(
        key,
        "VCC"
            | "VDD"
            | "VBUS"
            | "VEE"
            | "VBAT"
            | "VSYS"
            | "AVDD"
            | "DVDD"
            | "PVDD"
            | "AVCC"
            | "DVCC"
            | "V+"
            | "V-"
            | "VP"
            | "VN"
            | "+12V"
            | "+5V"
            | "+3V3"
            | "+3.3V"
            | "+15V"
            | "+24V"
            | "+1V8"
            | "+1.8V"
            | "-12V"
            | "-5V"
            | "-15V"
            | "12V"
            | "5V"
            | "3V3"
            | "3.3V"
            | "24V"
    ) || key.starts_with("VCC")
        || key.starts_with("VDD")
        || key.starts_with("VBUS")
        || key.starts_with('+')
    {
        return NetKind::Supply;
    }
    NetKind::Signal
}

fn strip_inline_comment(line: &str) -> &str {
    let mut paren_depth = 0usize;
    let mut brace_depth = 0usize;
    let mut in_single = false;
    let mut in_double = false;
    for (idx, ch) in line.char_indices() {
        match ch {
            '\'' if !in_double => in_single = !in_single,
            '"' if !in_single => in_double = !in_double,
            '(' if !in_single && !in_double => paren_depth = paren_depth.saturating_add(1),
            ')' if !in_single && !in_double => paren_depth = paren_depth.saturating_sub(1),
            '{' if !in_single && !in_double => brace_depth = brace_depth.saturating_add(1),
            '}' if !in_single && !in_double => brace_depth = brace_depth.saturating_sub(1),
            ';' if !in_single && !in_double && paren_depth == 0 && brace_depth == 0 => {
                return &line[..idx];
            }
            _ => {}
        }
    }
    line
}

fn unfold_spice_lines(source: &str, fallback_title: &str) -> (String, Vec<String>) {
    let mut title: Option<String> = None;
    let mut logical: Vec<String> = Vec::new();
    let mut raw_iter = source.lines().peekable();

    // First non-empty line is traditionally the SPICE title card unless it's a dot directive.
    while let Some(first) = raw_iter.peek().copied() {
        let trimmed = first.trim();
        if trimmed.is_empty() {
            raw_iter.next();
            continue;
        }
        if trimmed.starts_with('.') {
            title = Some(fallback_title.to_owned());
        } else {
            let cleaned = trimmed.trim_start_matches('*').trim();
            title = Some(if cleaned.is_empty() {
                fallback_title.to_owned()
            } else {
                cleaned.to_owned()
            });
            raw_iter.next();
        }
        break;
    }

    for raw in raw_iter {
        let t = raw.trim_start();
        if t.is_empty() || t.starts_with('*') {
            continue;
        }
        let uncommented = strip_inline_comment(t).trim();
        if uncommented.is_empty() {
            continue;
        }
        if let Some(cont) = uncommented.strip_prefix('+') {
            let rest = cont.trim();
            if !rest.is_empty() {
                if let Some(prev) = logical.last_mut() {
                    prev.push(' ');
                    prev.push_str(rest);
                }
            }
        } else {
            logical.push(uncommented.to_owned());
        }
    }

    (
        title.unwrap_or_else(|| fallback_title.to_owned()),
        logical,
    )
}

fn tokenize_spice_line(line: &str) -> Vec<String> {
    let mut tokens: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut paren_depth = 0usize;
    let mut brace_depth = 0usize;
    let mut in_single = false;
    let mut in_double = false;
    let mut chars = line.chars().peekable();

    while let Some(ch) = chars.next() {
        match ch {
            '\'' if !in_double => {
                in_single = !in_single;
                cur.push(ch);
            }
            '"' if !in_single => {
                in_double = !in_double;
                cur.push(ch);
            }
            '(' if !in_single && !in_double => {
                paren_depth = paren_depth.saturating_add(1);
                cur.push(ch);
            }
            ')' if !in_single && !in_double => {
                paren_depth = paren_depth.saturating_sub(1);
                cur.push(ch);
            }
            '{' if !in_single && !in_double => {
                brace_depth = brace_depth.saturating_add(1);
                cur.push(ch);
            }
            '}' if !in_single && !in_double => {
                brace_depth = brace_depth.saturating_sub(1);
                cur.push(ch);
            }
            c if (c.is_ascii_whitespace() || c == ',')
                && !in_single
                && !in_double
                && paren_depth == 0
                && brace_depth == 0 =>
            {
                if !cur.is_empty() {
                    tokens.push(std::mem::take(&mut cur));
                }
            }
            _ => cur.push(ch),
        }
    }
    if !cur.is_empty() {
        tokens.push(cur);
    }

    // Merge detached `(` expressions (e.g. `SIN (0 5 1k)` -> `SIN(0 5 1k)`)
    // and detached `key = val` triplets -> `key=val`.
    let mut merged: Vec<String> = Vec::with_capacity(tokens.len());
    let mut i = 0usize;
    while i < tokens.len() {
        if i + 2 < tokens.len() && tokens[i + 1] == "=" {
            merged.push(format!("{}={}", tokens[i], tokens[i + 2]));
            i += 3;
            continue;
        }
        if i + 1 < tokens.len() && tokens[i + 1].starts_with('(') {
            let prev_up = tokens[i].to_ascii_uppercase();
            if matches!(
                prev_up.as_str(),
                "SIN" | "PULSE" | "PWL" | "EXP" | "SFFM" | "AM" | "VALUE" | "TABLE"
            ) {
                merged.push(format!("{}{}", tokens[i], tokens[i + 1]));
                i += 2;
                continue;
            }
        }
        merged.push(tokens[i].clone());
        i += 1;
    }
    merged
}

fn parse_spice_netlist(source: &str, display_name: &str) -> Result<SpiceNetlist, String> {
    let (title, logical_lines) = unfold_spice_lines(source, display_name);
    let mut top = ScopeBuilder::new("Top-Level", Vec::new());
    let mut subckt_builders: Vec<ScopeBuilder> = Vec::new();
    let mut active_subckt: Option<ScopeBuilder> = None;
    let mut models: Vec<SpiceModel> = Vec::new();
    let mut sim_directives: Vec<SimDirective> = Vec::new();
    let mut params: Vec<SpiceParam> = Vec::new();
    let mut in_control = false;

    for line in &logical_lines {
        let lower = line.to_ascii_lowercase();
        if in_control {
            if lower == ".endc" || lower.starts_with(".endc ") {
                in_control = false;
            } else if lower.starts_with("tran ") {
                sim_directives.push(SimDirective {
                    kind: SimKind::Tran,
                    raw_line: format!(".{line}"),
                });
            } else if lower.starts_with("ac ") {
                sim_directives.push(SimDirective {
                    kind: SimKind::Ac,
                    raw_line: format!(".{line}"),
                });
            } else if lower.starts_with("dc ") {
                sim_directives.push(SimDirective {
                    kind: SimKind::Dc,
                    raw_line: format!(".{line}"),
                });
            } else if lower == "op" || lower.starts_with("op ") {
                sim_directives.push(SimDirective {
                    kind: SimKind::Op,
                    raw_line: format!(".{line}"),
                });
            }
            continue;
        }

        if lower.starts_with('.') {
            let tokens = tokenize_spice_line(line);
            let Some(cmd) = tokens.first().map(|s| s.to_ascii_lowercase()) else {
                continue;
            };
            match cmd.as_str() {
                ".control" => {
                    in_control = true;
                }
                ".end" => {
                    if active_subckt.is_none() {
                        break;
                    }
                }
                ".subckt" => {
                    if let Some(prev) = active_subckt.take() {
                        subckt_builders.push(prev);
                    }
                    if let Some(sub_name) = tokens.get(1) {
                        let mut ports = Vec::new();
                        for tok in tokens.iter().skip(2) {
                            let up = tok.to_ascii_uppercase();
                            if up == "PARAMS:" || tok.contains('=') {
                                break;
                            }
                            ports.push(tok.clone());
                        }
                        active_subckt = Some(ScopeBuilder::new(sub_name.clone(), ports));
                    }
                }
                ".ends" => {
                    if let Some(sub) = active_subckt.take() {
                        subckt_builders.push(sub);
                    }
                }
                ".model" => {
                    if tokens.len() >= 3 {
                        let mname = tokens[1].clone();
                        let raw_kind = tokens[2].clone();
                        let (mkind, inline_params) = if let Some(idx) = raw_kind.find('(') {
                            (
                                raw_kind[..idx].to_owned(),
                                raw_kind[idx..].trim_matches(['(', ')']).to_owned(),
                            )
                        } else {
                            (raw_kind, String::new())
                        };
                        let mut rest_parts = Vec::new();
                        if !inline_params.is_empty() {
                            rest_parts.push(inline_params);
                        }
                        for tok in tokens.iter().skip(3) {
                            rest_parts.push(tok.trim_matches(['(', ')']).to_owned());
                        }
                        models.push(SpiceModel {
                            name: mname,
                            kind: mkind,
                            params: rest_parts.join(" "),
                        });
                    }
                }
                ".tran" => sim_directives.push(SimDirective {
                    kind: SimKind::Tran,
                    raw_line: line.clone(),
                }),
                ".ac" => sim_directives.push(SimDirective {
                    kind: SimKind::Ac,
                    raw_line: line.clone(),
                }),
                ".dc" => sim_directives.push(SimDirective {
                    kind: SimKind::Dc,
                    raw_line: line.clone(),
                }),
                ".op" => sim_directives.push(SimDirective {
                    kind: SimKind::Op,
                    raw_line: line.clone(),
                }),
                ".meas" | ".measure" => sim_directives.push(SimDirective {
                    kind: SimKind::Meas,
                    raw_line: line.clone(),
                }),
                ".param" | ".parameter" => {
                    for tok in tokens.iter().skip(1) {
                        if let Some((k, v)) = tok.split_once('=') {
                            params.push(SpiceParam {
                                name: k.trim().to_owned(),
                                value: v.trim().to_owned(),
                            });
                        }
                    }
                }
                _ => {}
            }
            continue;
        }

        let target = active_subckt.as_mut().unwrap_or(&mut top);
        parse_element_line(line, target);
    }

    if let Some(sub) = active_subckt.take() {
        subckt_builders.push(sub);
    }

    let subckt_ports: HashMap<String, Vec<String>> = subckt_builders
        .iter()
        .map(|s| (s.name.to_ascii_uppercase(), s.ports.clone()))
        .collect();

    let mut scopes: Vec<SpiceScope> = Vec::new();
    let top_scope = top.finish(&models, &subckt_ports);
    let top_has_elements = !top_scope.components.is_empty();
    if top_has_elements || subckt_builders.is_empty() {
        scopes.push(top_scope);
    }
    for sb in subckt_builders {
        let finished = sb.finish(&models, &subckt_ports);
        if !finished.components.is_empty() {
            scopes.push(finished);
        }
    }

    let total_components: usize = scopes.iter().map(|s| s.components.len()).sum();
    if total_components == 0 && models.is_empty() && sim_directives.is_empty() {
        return Err("No SPICE circuit elements or directives found in file.".into());
    }
    if scopes.is_empty() {
        return Err("SPICE netlist contains no renderable circuit elements.".into());
    }

    Ok(SpiceNetlist {
        title,
        scopes,
        active_scope: 0,
        models,
        sim_directives,
        params,
    })
}

fn detect_source_waveform(tokens: &[String]) -> SourceWaveform {
    for tok in tokens {
        let up = tok.to_ascii_uppercase();
        if up.starts_with("SIN") {
            return SourceWaveform::Sin;
        }
        if up.starts_with("PULSE") || up.starts_with("PWL") {
            return SourceWaveform::Pulse;
        }
        if up == "AC" || up.starts_with("AC(") {
            return SourceWaveform::Ac;
        }
        if up == "DC" {
            return SourceWaveform::Dc;
        }
    }
    SourceWaveform::Dc
}

fn compact_source_value(tokens: &[String]) -> String {
    if tokens.is_empty() {
        return "0".to_owned();
    }
    let joined = tokens.join(" ");
    if joined.len() <= 20 {
        return joined;
    }
    // Extract concise primary descriptor for canvas display.
    let first_up = tokens[0].to_ascii_uppercase();
    if first_up == "DC" && tokens.len() >= 2 {
        return format!("DC {}", tokens[1]);
    }
    if first_up.starts_with("SIN(") {
        return "SIN(…)".to_owned();
    }
    if first_up.starts_with("PULSE(") {
        return "PULSE(…)".to_owned();
    }
    if first_up.starts_with("PWL(") {
        return "PWL(…)".to_owned();
    }
    truncate_chars(&joined, 18)
}

fn parse_element_line(line: &str, scope: &mut ScopeBuilder) {
    let tokens = tokenize_spice_line(line);
    if tokens.len() < 3 {
        return;
    }
    let refdes = tokens[0].clone();
    let Some(first_ch) = refdes.chars().next().map(|c| c.to_ascii_uppercase()) else {
        return;
    };

    match first_ch {
        'K' => {
            // Coupled inductors: `K1 L1 L2 [L3 ...] 0.99`
            if tokens.len() >= 4 {
                let k_val = tokens.last().cloned().unwrap_or_default();
                let inductors: Vec<String> = tokens[1..tokens.len().saturating_sub(1)].to_vec();
                let badge_label = format!("{refdes} · k={k_val}");
                scope.couplings.push(SpiceCoupling {
                    refdes,
                    inductors,
                    comp_indices: Vec::new(),
                    k_value: k_val,
                    badge_label,
                    raw_line: line.to_owned(),
                });
            }
        }
        'R' | 'C' | 'L' => {
            if tokens.len() < 4 {
                return;
            }
            let n1 = scope.intern_net(&tokens[1]);
            let n2 = scope.intern_net(&tokens[2]);
            let kind = match first_ch {
                'R' => ComponentKind::Resistor,
                'C' => ComponentKind::Capacitor,
                _ => ComponentKind::Inductor,
            };
            let value = tokens[3].clone();
            let extra_params = tokens[4..].to_vec();
            scope.components.push(SpiceComponent {
                refdes,
                kind,
                pins: vec![
                    PinConnection {
                        pin_label: "1".into(),
                        net_idx: n1,
                    },
                    PinConnection {
                        pin_label: "2".into(),
                        net_idx: n2,
                    },
                ],
                value,
                model_ref: None,
                extra_params,
                raw_line: line.to_owned(),
            });
        }
        'D' => {
            if tokens.len() < 4 {
                return;
            }
            let anode = scope.intern_net(&tokens[1]);
            let cathode = scope.intern_net(&tokens[2]);
            let model = tokens[3].clone();
            let extra_params = tokens[4..].to_vec();
            scope.components.push(SpiceComponent {
                refdes,
                kind: ComponentKind::Diode,
                pins: vec![
                    PinConnection {
                        pin_label: "A".into(),
                        net_idx: anode,
                    },
                    PinConnection {
                        pin_label: "K".into(),
                        net_idx: cathode,
                    },
                ],
                value: model.clone(),
                model_ref: Some(model),
                extra_params,
                raw_line: line.to_owned(),
            });
        }
        'V' | 'I' => {
            if tokens.len() < 3 {
                return;
            }
            let np = scope.intern_net(&tokens[1]);
            let nm = scope.intern_net(&tokens[2]);
            let rest = &tokens[3..];
            let wf = detect_source_waveform(rest);
            let value = compact_source_value(rest);
            let full_spec = if rest.is_empty() {
                Vec::new()
            } else {
                vec![rest.join(" ")]
            };
            let kind = if first_ch == 'V' {
                ComponentKind::VoltageSource(wf)
            } else {
                ComponentKind::CurrentSource(wf)
            };
            scope.components.push(SpiceComponent {
                refdes,
                kind,
                pins: vec![
                    PinConnection {
                        pin_label: "+".into(),
                        net_idx: np,
                    },
                    PinConnection {
                        pin_label: "−".into(),
                        net_idx: nm,
                    },
                ],
                value,
                model_ref: None,
                extra_params: full_spec,
                raw_line: line.to_owned(),
            });
        }
        'Q' => {
            // BJT: `Q1 nc nb ne [ns] model [params...]`
            let positional = count_positional_tokens(&tokens[1..]);
            if positional < 4 {
                return;
            }
            let has_substrate = positional >= 5;
            let nc = scope.intern_net(&tokens[1]);
            let nb = scope.intern_net(&tokens[2]);
            let ne = scope.intern_net(&tokens[3]);
            let mut pins = vec![
                PinConnection {
                    pin_label: "C".into(),
                    net_idx: nc,
                },
                PinConnection {
                    pin_label: "B".into(),
                    net_idx: nb,
                },
                PinConnection {
                    pin_label: "E".into(),
                    net_idx: ne,
                },
            ];
            let model_idx = if has_substrate {
                let ns = scope.intern_net(&tokens[4]);
                pins.push(PinConnection {
                    pin_label: "S".into(),
                    net_idx: ns,
                });
                5
            } else {
                4
            };
            let model = tokens.get(model_idx).cloned().unwrap_or_default();
            let is_pnp = model.to_ascii_uppercase().contains("PNP")
                || model.to_ascii_uppercase().starts_with("2N3906")
                || model.to_ascii_uppercase().starts_with("2N2907")
                || model.to_ascii_uppercase().starts_with("BC55");
            let extra_params = tokens.get(model_idx + 1..).unwrap_or(&[]).to_vec();
            scope.components.push(SpiceComponent {
                refdes,
                kind: ComponentKind::Bjt { is_pnp },
                pins,
                value: model.clone(),
                model_ref: Some(model),
                extra_params,
                raw_line: line.to_owned(),
            });
        }
        'M' => {
            // MOSFET: `M1 nd ng ns [nb] model [L=... W=...]`
            let positional = count_positional_tokens(&tokens[1..]);
            if positional < 4 {
                return;
            }
            let has_bulk = positional >= 5;
            let nd = scope.intern_net(&tokens[1]);
            let ng = scope.intern_net(&tokens[2]);
            let ns = scope.intern_net(&tokens[3]);
            let mut pins = vec![
                PinConnection {
                    pin_label: "D".into(),
                    net_idx: nd,
                },
                PinConnection {
                    pin_label: "G".into(),
                    net_idx: ng,
                },
                PinConnection {
                    pin_label: "S".into(),
                    net_idx: ns,
                },
            ];
            let model_idx = if has_bulk {
                let nb = scope.intern_net(&tokens[4]);
                pins.push(PinConnection {
                    pin_label: "B".into(),
                    net_idx: nb,
                });
                5
            } else {
                4
            };
            let model = tokens.get(model_idx).cloned().unwrap_or_default();
            let up = model.to_ascii_uppercase();
            let is_pmos = up.contains("PMOS")
                || up.contains("PFET")
                || up.contains("PCH")
                || up.starts_with("IRF9")
                || up.starts_with("BSS84")
                || up.starts_with("PM_");
            let extra_params = tokens.get(model_idx + 1..).unwrap_or(&[]).to_vec();
            scope.components.push(SpiceComponent {
                refdes,
                kind: ComponentKind::Mosfet { is_pmos },
                pins,
                value: model.clone(),
                model_ref: Some(model),
                extra_params,
                raw_line: line.to_owned(),
            });
        }
        'J' => {
            // JFET: `J1 nd ng ns model [params...]`
            if tokens.len() < 5 {
                return;
            }
            let nd = scope.intern_net(&tokens[1]);
            let ng = scope.intern_net(&tokens[2]);
            let ns = scope.intern_net(&tokens[3]);
            let model = tokens[4].clone();
            let up = model.to_ascii_uppercase();
            let is_pjfet = up.contains("PJF") || up.contains("PJFET");
            let extra_params = tokens[5..].to_vec();
            scope.components.push(SpiceComponent {
                refdes,
                kind: ComponentKind::Jfet { is_pjfet },
                pins: vec![
                    PinConnection {
                        pin_label: "D".into(),
                        net_idx: nd,
                    },
                    PinConnection {
                        pin_label: "G".into(),
                        net_idx: ng,
                    },
                    PinConnection {
                        pin_label: "S".into(),
                        net_idx: ns,
                    },
                ],
                value: model.clone(),
                model_ref: Some(model),
                extra_params,
                raw_line: line.to_owned(),
            });
        }
        'E' | 'G' => {
            // VCVS / VCCS: `E1 n+ n- nc+ nc- gain` or behavioral `E1 n+ n- VALUE={...}`
            if tokens.len() < 4 {
                return;
            }
            let np = scope.intern_net(&tokens[1]);
            let nm = scope.intern_net(&tokens[2]);
            let is_behavioral = tokens[3].contains('=')
                || tokens[3].to_ascii_uppercase().starts_with("VALUE")
                || tokens[3].to_ascii_uppercase().starts_with("TABLE")
                || tokens.len() < 6;
            let (pins, value, extra) = if is_behavioral {
                (
                    vec![
                        PinConnection {
                            pin_label: "+".into(),
                            net_idx: np,
                        },
                        PinConnection {
                            pin_label: "−".into(),
                            net_idx: nm,
                        },
                    ],
                    truncate_chars(&tokens[3..].join(" "), 18),
                    tokens[3..].to_vec(),
                )
            } else {
                let ncp = scope.intern_net(&tokens[3]);
                let ncm = scope.intern_net(&tokens[4]);
                (
                    vec![
                        PinConnection {
                            pin_label: "+".into(),
                            net_idx: np,
                        },
                        PinConnection {
                            pin_label: "−".into(),
                            net_idx: nm,
                        },
                        PinConnection {
                            pin_label: "c+".into(),
                            net_idx: ncp,
                        },
                        PinConnection {
                            pin_label: "c−".into(),
                            net_idx: ncm,
                        },
                    ],
                    tokens[5].clone(),
                    tokens[6..].to_vec(),
                )
            };
            let kind = if first_ch == 'E' {
                ComponentKind::ControlledVoltage {
                    current_sensed: false,
                }
            } else {
                ComponentKind::ControlledCurrent {
                    current_sensed: false,
                }
            };
            scope.components.push(SpiceComponent {
                refdes,
                kind,
                pins,
                value,
                model_ref: None,
                extra_params: extra,
                raw_line: line.to_owned(),
            });
        }
        'F' | 'H' => {
            // CCCS / CCVS: `F1 n+ n- Vcontrol gain`
            if tokens.len() < 5 {
                return;
            }
            let np = scope.intern_net(&tokens[1]);
            let nm = scope.intern_net(&tokens[2]);
            let ctrl = tokens[3].clone();
            let gain = tokens[4].clone();
            let kind = if first_ch == 'H' {
                ComponentKind::ControlledVoltage {
                    current_sensed: true,
                }
            } else {
                ComponentKind::ControlledCurrent {
                    current_sensed: true,
                }
            };
            let mut extra = vec![format!("sense={ctrl}")];
            extra.extend_from_slice(&tokens[5..]);
            scope.components.push(SpiceComponent {
                refdes,
                kind,
                pins: vec![
                    PinConnection {
                        pin_label: "+".into(),
                        net_idx: np,
                    },
                    PinConnection {
                        pin_label: "−".into(),
                        net_idx: nm,
                    },
                ],
                value: format!("{gain}·I({ctrl})"),
                model_ref: None,
                extra_params: extra,
                raw_line: line.to_owned(),
            });
        }
        'S' => {
            // Voltage-controlled switch: `S1 n+ n- nc+ nc- model`
            if tokens.len() < 6 {
                return;
            }
            let np = scope.intern_net(&tokens[1]);
            let nm = scope.intern_net(&tokens[2]);
            let ncp = scope.intern_net(&tokens[3]);
            let ncm = scope.intern_net(&tokens[4]);
            let model = tokens[5].clone();
            let extra = tokens[6..].to_vec();
            scope.components.push(SpiceComponent {
                refdes,
                kind: ComponentKind::Switch {
                    current_controlled: false,
                },
                pins: vec![
                    PinConnection {
                        pin_label: "+".into(),
                        net_idx: np,
                    },
                    PinConnection {
                        pin_label: "−".into(),
                        net_idx: nm,
                    },
                    PinConnection {
                        pin_label: "c+".into(),
                        net_idx: ncp,
                    },
                    PinConnection {
                        pin_label: "c−".into(),
                        net_idx: ncm,
                    },
                ],
                value: model.clone(),
                model_ref: Some(model),
                extra_params: extra,
                raw_line: line.to_owned(),
            });
        }
        'W' => {
            // Current-controlled switch: `W1 n+ n- Vcontrol model`
            if tokens.len() < 5 {
                return;
            }
            let np = scope.intern_net(&tokens[1]);
            let nm = scope.intern_net(&tokens[2]);
            let ctrl = tokens[3].clone();
            let model = tokens[4].clone();
            let mut extra = vec![format!("sense={ctrl}")];
            extra.extend_from_slice(&tokens[5..]);
            scope.components.push(SpiceComponent {
                refdes,
                kind: ComponentKind::Switch {
                    current_controlled: true,
                },
                pins: vec![
                    PinConnection {
                        pin_label: "+".into(),
                        net_idx: np,
                    },
                    PinConnection {
                        pin_label: "−".into(),
                        net_idx: nm,
                    },
                ],
                value: model.clone(),
                model_ref: Some(model),
                extra_params: extra,
                raw_line: line.to_owned(),
            });
        }
        'X' => {
            // Subcircuit IC instance: `X1 n1 n2 ... nk subckt_name [PARAMS: k=v ...]`
            let positional = count_positional_tokens(&tokens[1..]);
            if positional < 2 {
                return;
            }
            let sub_idx = positional; // tokens[0] is Xname, tokens[1..sub_idx] are nodes, tokens[sub_idx] is subckt
            let subckt_name = tokens[sub_idx].clone();
            let mut pins = Vec::with_capacity(positional.saturating_sub(1));
            for (i, node_tok) in tokens[1..sub_idx].iter().enumerate() {
                let net_idx = scope.intern_net(node_tok);
                pins.push(PinConnection {
                    pin_label: format!("P{}", i + 1),
                    net_idx,
                });
            }
            let extra_params: Vec<String> = tokens
                .get(sub_idx + 1..)
                .unwrap_or(&[])
                .iter()
                .filter(|t| !t.eq_ignore_ascii_case("PARAMS:"))
                .cloned()
                .collect();
            scope.components.push(SpiceComponent {
                refdes,
                kind: ComponentKind::Subcircuit,
                pins,
                value: subckt_name.clone(),
                model_ref: Some(subckt_name),
                extra_params,
                raw_line: line.to_owned(),
            });
        }
        _ => {}
    }
}

fn count_positional_tokens(tokens: &[String]) -> usize {
    let mut count = 0usize;
    for tok in tokens {
        if tok.contains('=') || tok.eq_ignore_ascii_case("PARAMS:") {
            break;
        }
        count += 1;
    }
    count
}

// ============================================================================
// Left-to-Right Signal-Flow Layered Schematic Layout
// ============================================================================

fn compute_circuit_layout(scope: &SpiceScope) -> CircuitLayout {
    let n = scope.components.len();
    if n == 0 {
        return CircuitLayout {
            components: Vec::new(),
            nets: Vec::new(),
            couplings: Vec::new(),
            bounds: Rect::from_min_max(Pos2::ZERO, Pos2::new(600.0, 400.0)),
        };
    }

    // 1. Build signal-flow adjacency between components (excluding Ground & Supply bus rails
    //    so power rails do not collapse all stages into column 1).
    let mut adj: Vec<Vec<usize>> = vec![Vec::new(); n];
    for net in &scope.nets {
        if net.kind.is_bus_rail() || net.pins.len() < 2 {
            continue;
        }
        let comps: Vec<usize> = {
            let mut s: Vec<usize> = net.pins.iter().map(|&(c, _)| c).collect();
            s.sort_unstable();
            s.dedup();
            s
        };
        if comps.len() > 24 {
            // Very high fanout clock/bus net: skip for layering to keep flow readable.
            continue;
        }
        for i in 0..comps.len() {
            for j in (i + 1)..comps.len() {
                adj[comps[i]].push(comps[j]);
                adj[comps[j]].push(comps[i]);
            }
        }
    }

    // Directed coupling edges (primary -> secondary) so transformer coils sit in adjacent layers.
    let mut coupling_next: Vec<Vec<usize>> = vec![Vec::new(); n];
    let mut coupling_prev: Vec<Vec<usize>> = vec![Vec::new(); n];
    for k in &scope.couplings {
        for pair in k.comp_indices.windows(2) {
            let a = pair[0];
            let b = pair[1];
            if a != b {
                coupling_next[a].push(b);
                coupling_prev[b].push(a);
            }
        }
    }

    // 2. Seed layer 0 with independent sources (or input-rail / first-port components).
    let mut layer: Vec<Option<usize>> = vec![None; n];
    let mut queue: VecDeque<usize> = VecDeque::new();

    for (i, comp) in scope.components.iter().enumerate() {
        if comp.kind.is_independent_source() {
            layer[i] = Some(0);
            queue.push_back(i);
        }
    }
    if queue.is_empty() {
        for (i, comp) in scope.components.iter().enumerate() {
            let touches_input = comp.pins.iter().any(|p| {
                scope
                    .nets
                    .get(p.net_idx)
                    .is_some_and(|net| net.kind == NetKind::InputRail)
            });
            if touches_input {
                layer[i] = Some(0);
                queue.push_back(i);
            }
        }
    }
    if queue.is_empty() && !scope.ports.is_empty() {
        let first_port = normalize_net_key(&scope.ports[0]);
        for (i, comp) in scope.components.iter().enumerate() {
            if comp.pins.iter().any(|p| {
                scope
                    .nets
                    .get(p.net_idx)
                    .is_some_and(|net| net.key == first_port)
            }) {
                layer[i] = Some(0);
                queue.push_back(i);
            }
        }
    }
    if queue.is_empty() {
        layer[0] = Some(0);
        queue.push_back(0);
    }

    // BFS layering.
    let run_bfs = |layer: &mut Vec<Option<usize>>, queue: &mut VecDeque<usize>| {
        while let Some(u) = queue.pop_front() {
            let lu = layer[u].unwrap_or(0);
            for &v in &coupling_next[u] {
                if layer[v].is_none() {
                    layer[v] = Some(lu + 1);
                    queue.push_back(v);
                }
            }
            for &v in &adj[u] {
                if layer[v].is_none() {
                    // Shunt elements connected only to the same net + GND stay at lu + 1.
                    layer[v] = Some(lu + 1);
                    queue.push_back(v);
                }
            }
        }
    };
    run_bfs(&mut layer, &mut queue);

    // Handle any remaining disconnected components (e.g. secondary side without K or supply decouplers).
    for i in 0..n {
        if layer[i].is_none() {
            let start_col = if scope.components[i].kind.is_independent_source() {
                0
            } else {
                1
            };
            layer[i] = Some(start_col);
            queue.push_back(i);
            run_bfs(&mut layer, &mut queue);
        }
    }

    // Push pure output-load elements (2-pin passives tied to OutputRail + Ground) to rightmost column.
    let current_max_layer = layer.iter().flatten().copied().max().unwrap_or(0);
    if current_max_layer >= 1 {
        for (i, comp) in scope.components.iter().enumerate() {
            if comp.kind.is_passive_two_pin() && comp.pins.len() == 2 {
                let n0 = scope.nets.get(comp.pins[0].net_idx).map(|net| net.kind);
                let n1 = scope.nets.get(comp.pins[1].net_idx).map(|net| net.kind);
                let is_output_load = matches!(
                    (n0, n1),
                    (Some(NetKind::OutputRail), Some(NetKind::Ground))
                        | (Some(NetKind::Ground), Some(NetKind::OutputRail))
                );
                if is_output_load {
                    layer[i] = Some(current_max_layer);
                }
            }
        }
    }

    // Group into columns and compact empty columns.
    let mut col_map: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (i, l) in layer.iter().enumerate() {
        col_map.entry(l.unwrap_or(0)).or_default().push(i);
    }
    let mut columns: Vec<Vec<usize>> = col_map.into_values().collect();
    let mut comp_col = vec![0usize; n];
    for (ci, col) in columns.iter().enumerate() {
        for &comp_idx in col {
            comp_col[comp_idx] = ci;
        }
    }

    // 3. Row ordering within each column (barycenter crossing minimization).
    if let Some(first_col) = columns.first_mut() {
        first_col.sort_by(|&a, &b| {
            let ka = if scope.components[a].kind.is_independent_source() {
                0u8
            } else {
                1u8
            };
            let kb = if scope.components[b].kind.is_independent_source() {
                0u8
            } else {
                1u8
            };
            ka.cmp(&kb)
                .then_with(|| scope.components[a].refdes.cmp(&scope.components[b].refdes))
        });
    }

    let mut comp_row = vec![0usize; n];
    for (ri, &comp_idx) in columns.first().into_iter().flatten().enumerate() {
        comp_row[comp_idx] = ri;
    }

    for ci in 1..columns.len() {
        let mut scored: Vec<(usize, f32)> = columns[ci]
            .iter()
            .map(|&u| {
                let mut sum = 0.0_f32;
                let mut weight = 0.0_f32;
                for &p in &coupling_prev[u] {
                    if comp_col[p] < ci {
                        sum += comp_row[p] as f32 * 4.0_f32;
                        weight += 4.0_f32;
                    }
                }
                for &nb in &adj[u] {
                    if comp_col[nb] < ci {
                        sum += comp_row[nb] as f32;
                        weight += 1.0_f32;
                    }
                }
                let bary = if weight > 0.0 {
                    sum / weight
                } else {
                    10_000.0_f32
                };
                (u, bary)
            })
            .collect();
        scored.sort_by(|a, b| {
            a.1.total_cmp(&b.1)
                .then_with(|| scope.components[a.0].refdes.cmp(&scope.components[b.0].refdes))
        });
        columns[ci] = scored.into_iter().map(|(u, _)| u).collect();
        for (ri, &comp_idx) in columns[ci].iter().enumerate() {
            comp_row[comp_idx] = ri;
        }
    }

    // 4. Determine component orientation & box dimensions.
    let mut orientations: Vec<CompOrientation> = vec![CompOrientation::Horizontal; n];
    let mut sizes: Vec<Vec2> = vec![Vec2::ZERO; n];
    for (i, comp) in scope.components.iter().enumerate() {
        let orient = choose_orientation(comp, &scope.nets);
        orientations[i] = orient;
        sizes[i] = component_box_size(comp, orient, &scope.nets);
    }

    // 5. Assign world coordinates for supply rail header, columns, and ground bus.
    let supply_nets: Vec<usize> = scope
        .nets
        .iter()
        .enumerate()
        .filter(|(_, net)| net.kind == NetKind::Supply && !net.pins.is_empty())
        .map(|(idx, _)| idx)
        .collect();
    let ground_nets: Vec<usize> = scope
        .nets
        .iter()
        .enumerate()
        .filter(|(_, net)| net.kind == NetKind::Ground && !net.pins.is_empty())
        .map(|(idx, _)| idx)
        .collect();

    let supply_rail_spacing = 28.0_f32;
    let body_top_y = if supply_nets.is_empty() {
        48.0_f32
    } else {
        48.0_f32 + (supply_nets.len() as f32) * supply_rail_spacing + 32.0_f32
    };

    let col_gap = 112.0_f32;
    let row_gap = 64.0_f32;
    let mut col_x = vec![0.0_f32; columns.len()];
    let mut col_w = vec![0.0_f32; columns.len()];
    let mut cursor_x = 80.0_f32;
    for (ci, col) in columns.iter().enumerate() {
        let w = col
            .iter()
            .map(|&u| sizes[u].x)
            .fold(110.0_f32, f32::max);
        col_x[ci] = cursor_x;
        col_w[ci] = w;
        cursor_x += w + col_gap;
    }

    let mut placed_by_idx: Vec<Option<PlacedComponent>> = vec![None; n];
    let mut max_bottom_y = body_top_y + 120.0_f32;

    // Vertically center sparser columns relative to the tallest column.
    let col_heights: Vec<f32> = columns
        .iter()
        .map(|col| {
            let sum: f32 = col.iter().map(|&u| sizes[u].y).sum();
            let gaps = col.len().saturating_sub(1) as f32 * row_gap;
            sum + gaps
        })
        .collect();
    let max_col_h = col_heights.iter().copied().fold(120.0_f32, f32::max);

    for (ci, col) in columns.iter().enumerate() {
        let pad_top = ((max_col_h - col_heights[ci]) * 0.5_f32).max(0.0_f32);
        let mut cursor_y = body_top_y + pad_top;
        for &u in col {
            let sz = sizes[u];
            let x = col_x[ci] + (col_w[ci] - sz.x) * 0.5_f32;
            let rect = Rect::from_min_size(Pos2::new(x, cursor_y), sz);
            let comp = &scope.components[u];
            let pins = compute_component_pins(comp, rect, orientations[u], &scope.nets);
            let subckt_header = if comp.kind == ComponentKind::Subcircuit {
                format!("{} · {}", comp.refdes, truncate_chars_cow(&comp.value, 12))
            } else {
                String::new()
            };
            max_bottom_y = max_bottom_y.max(rect.bottom());
            placed_by_idx[u] = Some(PlacedComponent {
                comp_idx: u,
                rect,
                orientation: orientations[u],
                pins,
                subckt_header,
            });
            cursor_y += sz.y + row_gap;
        }
    }

    let placed_components: Vec<PlacedComponent> = placed_by_idx
        .into_iter()
        .enumerate()
        .map(|(i, p)| {
            p.unwrap_or_else(|| PlacedComponent {
                comp_idx: i,
                rect: Rect::from_min_size(Pos2::ZERO, Vec2::new(100.0, 60.0)),
                orientation: CompOrientation::Horizontal,
                pins: Vec::new(),
                subckt_header: String::new(),
            })
        })
        .collect();

    let rail_left = 48.0_f32;
    let rail_right = (cursor_x - col_gap + 44.0_f32).max(rail_left + 260.0_f32);
    let ground_rail_base_y = max_bottom_y + 62.0_f32;

    // 6. Route every net cleanly.
    let mut routed_nets: Vec<RoutedNet> = Vec::with_capacity(scope.nets.len());
    let mut supply_track = 0usize;
    let mut ground_track = 0usize;
    let mut signal_channel = 0usize;

    // Track bottommost/topmost component per column for clean direct bus taps.
    let mut col_top_comp: HashMap<usize, usize> = HashMap::new();
    let mut col_bot_comp: HashMap<usize, usize> = HashMap::new();
    for (ci, col) in columns.iter().enumerate() {
        if let Some(&first) = col.first() {
            col_top_comp.insert(ci, first);
        }
        if let Some(&last) = col.last() {
            col_bot_comp.insert(ci, last);
        }
    }

    for (net_idx, net) in scope.nets.iter().enumerate() {
        if net.pins.is_empty() {
            routed_nets.push(RoutedNet {
                net_idx,
                segments: Vec::new(),
                junctions: Vec::new(),
                stubs: Vec::new(),
                rail_bar: None,
                label_pos: None,
                bounds: None,
            });
            continue;
        }

        let pin_infos: Vec<(usize, Pos2, PinSide)> = net
            .pins
            .iter()
            .filter_map(|&(ci, pi)| {
                placed_components
                    .get(ci)
                    .and_then(|pc| pc.pins.get(pi))
                    .map(|pp| (ci, pp.pos, pp.side))
            })
            .collect();

        match net.kind {
            NetKind::Ground => {
                let rail_y = ground_rail_base_y + (ground_track as f32) * 26.0_f32;
                ground_track += 1;
                let mut segments = Vec::new();
                let mut junctions = Vec::new();
                let mut stubs = Vec::new();
                for &(ci, pos, side) in &pin_infos {
                    let is_bottom_row = col_bot_comp.get(&comp_col[ci]) == Some(&ci);
                    if is_bottom_row && side != PinSide::Top {
                        let drop_x = match side {
                            PinSide::Left => pos.x - 14.0_f32,
                            PinSide::Right => pos.x + 14.0_f32,
                            _ => pos.x,
                        };
                        if (drop_x - pos.x).abs() > 0.5_f32 {
                            segments.push([pos, Pos2::new(drop_x, pos.y)]);
                        }
                        let foot = Pos2::new(drop_x, rail_y);
                        segments.push([Pos2::new(drop_x, pos.y), foot]);
                        junctions.push(foot);
                    } else {
                        let start = match side {
                            PinSide::Left => {
                                let elbow = Pos2::new(pos.x - 12.0_f32, pos.y);
                                segments.push([pos, elbow]);
                                elbow
                            }
                            PinSide::Right => {
                                let elbow = Pos2::new(pos.x + 12.0_f32, pos.y);
                                segments.push([pos, elbow]);
                                elbow
                            }
                            _ => pos,
                        };
                        let end = Pos2::new(start.x, start.y + 18.0_f32);
                        stubs.push(RailStub {
                            pin_pos: start,
                            end_pos: end,
                            kind: RailStubKind::GroundSymbol,
                        });
                    }
                }
                routed_nets.push(RoutedNet {
                    net_idx,
                    segments,
                    junctions,
                    stubs,
                    rail_bar: Some([Pos2::new(rail_left, rail_y), Pos2::new(rail_right, rail_y)]),
                    label_pos: Some(Pos2::new(rail_left + 12.0_f32, rail_y)),
                    bounds: None,
                });
            }
            NetKind::Supply => {
                let rail_y = 48.0_f32 + (supply_track as f32) * supply_rail_spacing;
                supply_track += 1;
                let mut segments = Vec::new();
                let mut junctions = Vec::new();
                let mut stubs = Vec::new();
                for &(ci, pos, side) in &pin_infos {
                    let is_top_row = col_top_comp.get(&comp_col[ci]) == Some(&ci);
                    if is_top_row && side != PinSide::Bottom {
                        let tap_x = match side {
                            PinSide::Left => pos.x - 14.0_f32,
                            PinSide::Right => pos.x + 14.0_f32,
                            _ => pos.x,
                        };
                        if (tap_x - pos.x).abs() > 0.5_f32 {
                            segments.push([pos, Pos2::new(tap_x, pos.y)]);
                        }
                        let head = Pos2::new(tap_x, rail_y);
                        segments.push([Pos2::new(tap_x, pos.y), head]);
                        junctions.push(head);
                    } else {
                        let start = match side {
                            PinSide::Left => {
                                let elbow = Pos2::new(pos.x - 12.0_f32, pos.y);
                                segments.push([pos, elbow]);
                                elbow
                            }
                            PinSide::Right => {
                                let elbow = Pos2::new(pos.x + 12.0_f32, pos.y);
                                segments.push([pos, elbow]);
                                elbow
                            }
                            _ => pos,
                        };
                        let end = Pos2::new(start.x, start.y - 18.0_f32);
                        stubs.push(RailStub {
                            pin_pos: start,
                            end_pos: end,
                            kind: RailStubKind::SupplyTag,
                        });
                    }
                }
                routed_nets.push(RoutedNet {
                    net_idx,
                    segments,
                    junctions,
                    stubs,
                    rail_bar: Some([Pos2::new(rail_left, rail_y), Pos2::new(rail_right, rail_y)]),
                    label_pos: Some(Pos2::new(rail_left + 12.0_f32, rail_y)),
                    bounds: None,
                });
            }
            NetKind::Signal | NetKind::InputRail | NetKind::OutputRail => {
                let channel_slot = signal_channel;
                signal_channel += 1;
                let routed = route_signal_net(net_idx, &pin_infos, channel_slot);
                routed_nets.push(routed);
            }
        }
    }

    // 7. Compute K-transformer magnetic coupling arcs between coupled inductors.
    let mut placed_couplings = Vec::new();
    for (ki, k) in scope.couplings.iter().enumerate() {
        for pair in k.comp_indices.windows(2) {
            let a = pair[0];
            let b = pair[1];
            let (Some(pa), Some(pb)) = (placed_components.get(a), placed_components.get(b)) else {
                continue;
            };
            let ca = pa.rect.center();
            let cb = pb.rect.center();
            let mid = Pos2::new((ca.x + cb.x) * 0.5_f32, (ca.y + cb.y) * 0.5_f32);
            let delta = cb - ca;
            let dist = delta.length().max(1.0_f32);
            let perp = Vec2::new(-delta.y / dist, delta.x / dist);
            // Bow upward (negative y) cleanly above the coils.
            let bow_dir = if perp.y <= 0.0 { perp } else { -perp };
            let bow = (dist * 0.28_f32).clamp(26.0_f32, 64.0_f32);
            let from_pos = Pos2::new(ca.x, pa.rect.top() + 8.0_f32);
            let to_pos = Pos2::new(cb.x, pb.rect.top() + 8.0_f32);
            let control_pos = mid + bow_dir * bow;
            let badge_pos = Pos2::new(
                (from_pos.x + 2.0_f32 * control_pos.x + to_pos.x) * 0.25_f32,
                (from_pos.y + 2.0_f32 * control_pos.y + to_pos.y) * 0.25_f32 - 12.0_f32,
            );
            let mut dot_positions = Vec::new();
            if let Some(p0) = pa.pins.first() {
                dot_positions.push(p0.pos + Vec2::new(6.0_f32, -8.0_f32));
            }
            if let Some(p0) = pb.pins.first() {
                dot_positions.push(p0.pos + Vec2::new(6.0_f32, -8.0_f32));
            }
            let mut k_bounds = Rect::from_two_pos(from_pos, to_pos);
            k_bounds.min.x = k_bounds.min.x.min(control_pos.x).min(badge_pos.x);
            k_bounds.min.y = k_bounds.min.y.min(control_pos.y).min(badge_pos.y);
            k_bounds.max.x = k_bounds.max.x.max(control_pos.x).max(badge_pos.x);
            k_bounds.max.y = k_bounds.max.y.max(control_pos.y).max(badge_pos.y);
            for &dp in &dot_positions {
                k_bounds.min.x = k_bounds.min.x.min(dp.x);
                k_bounds.min.y = k_bounds.min.y.min(dp.y);
                k_bounds.max.x = k_bounds.max.x.max(dp.x);
                k_bounds.max.y = k_bounds.max.y.max(dp.y);
            }
            placed_couplings.push(PlacedCoupling {
                coupling_idx: ki,
                from_pos,
                to_pos,
                control_pos,
                badge_pos,
                dot_positions,
                bounds: k_bounds,
            });
        }
    }

    // 7b. Nudge signal net labels clear of component bodies, refdes/value text,
    //     coupling badges, rail tags, and previously placed net pills.
    resolve_signal_net_label_positions(
        scope,
        &placed_components,
        &placed_couplings,
        &mut routed_nets,
    );

    // 7c. Precompute tight world-space bounding boxes for per-frame frustum culling & hit testing.
    for rn in &mut routed_nets {
        let mut b: Option<Rect> = None;
        if let Some([a, c]) = rn.rail_bar {
            extend_bounds(&mut b, a);
            extend_bounds(&mut b, c);
        }
        for &[a, c] in &rn.segments {
            extend_bounds(&mut b, a);
            extend_bounds(&mut b, c);
        }
        for stub in &rn.stubs {
            extend_bounds(&mut b, stub.pin_pos);
            extend_bounds(&mut b, stub.end_pos);
        }
        for &j in &rn.junctions {
            extend_bounds(&mut b, j);
        }
        if let Some(lp) = rn.label_pos {
            extend_bounds(&mut b, lp);
        }
        rn.bounds = b;
    }

    // 8. Compute enclosing world bounds.
    let mut min_x = rail_left - 24.0_f32;
    let mut max_x = rail_right + 24.0_f32;
    let mut min_y = 20.0_f32;
    let mut max_y = if ground_nets.is_empty() {
        max_bottom_y + 44.0_f32
    } else {
        ground_rail_base_y + (ground_nets.len() as f32) * 26.0_f32 + 28.0_f32
    };

    for pc in &placed_components {
        min_x = min_x.min(pc.rect.left() - 36.0_f32);
        max_x = max_x.max(pc.rect.right() + 36.0_f32);
        min_y = min_y.min(pc.rect.top() - 36.0_f32);
        max_y = max_y.max(pc.rect.bottom() + 40.0_f32);
    }
    for rn in &routed_nets {
        for seg in &rn.segments {
            for pt in seg {
                min_x = min_x.min(pt.x - 24.0_f32);
                max_x = max_x.max(pt.x + 24.0_f32);
                min_y = min_y.min(pt.y - 24.0_f32);
                max_y = max_y.max(pt.y + 24.0_f32);
            }
        }
        for stub in &rn.stubs {
            min_x = min_x.min(stub.end_pos.x - 24.0_f32);
            max_x = max_x.max(stub.end_pos.x + 24.0_f32);
            min_y = min_y.min(stub.end_pos.y - 24.0_f32);
            max_y = max_y.max(stub.end_pos.y + 20.0_f32);
        }
        if let Some(lp) = rn.label_pos {
            let pill_sz = scope
                .nets
                .get(rn.net_idx)
                .map(|n| estimated_net_pill_world_size(&n.name))
                .unwrap_or(Vec2::new(48.0_f32, 26.0_f32));
            min_x = min_x.min(lp.x - pill_sz.x * 0.5_f32 - 12.0_f32);
            max_x = max_x.max(lp.x + pill_sz.x * 0.5_f32 + 12.0_f32);
            min_y = min_y.min(lp.y - pill_sz.y * 0.5_f32 - 12.0_f32);
            max_y = max_y.max(lp.y + pill_sz.y * 0.5_f32 + 12.0_f32);
        }
    }
    for kc in &placed_couplings {
        min_y = min_y.min(kc.badge_pos.y - 24.0_f32);
    }

    CircuitLayout {
        components: placed_components,
        nets: routed_nets,
        couplings: placed_couplings,
        bounds: Rect::from_min_max(Pos2::new(min_x, min_y), Pos2::new(max_x, max_y)),
    }
}

fn choose_orientation(comp: &SpiceComponent, nets: &[SpiceNet]) -> CompOrientation {
    match comp.kind {
        ComponentKind::VoltageSource(_) | ComponentKind::CurrentSource(_) => {
            CompOrientation::Vertical
        }
        ComponentKind::Resistor
        | ComponentKind::Capacitor
        | ComponentKind::Inductor
        | ComponentKind::Diode => {
            if comp.pins.len() == 2 {
                let k0 = nets.get(comp.pins[0].net_idx).map(|n| n.kind);
                let k1 = nets.get(comp.pins[1].net_idx).map(|n| n.kind);
                let is_shunt_rail = matches!(
                    (k0, k1),
                    (Some(NetKind::Ground), _)
                        | (_, Some(NetKind::Ground))
                        | (Some(NetKind::Supply), _)
                        | (_, Some(NetKind::Supply))
                );
                if is_shunt_rail {
                    return CompOrientation::Vertical;
                }
            }
            CompOrientation::Horizontal
        }
        _ => CompOrientation::Horizontal,
    }
}

fn component_box_size(
    comp: &SpiceComponent,
    orientation: CompOrientation,
    nets: &[SpiceNet],
) -> Vec2 {
    match comp.kind {
        ComponentKind::Subcircuit => {
            let mut side_pins = 0usize;
            for p in &comp.pins {
                let kind = nets.get(p.net_idx).map(|n| n.kind);
                if !matches!(kind, Some(NetKind::Ground | NetKind::Supply)) {
                    side_pins += 1;
                }
            }
            let per_side = side_pins.div_ceil(2).max(2);
            Vec2::new(148.0_f32, 46.0_f32 + (per_side as f32) * 22.0_f32)
        }
        ComponentKind::Bjt { .. } | ComponentKind::Mosfet { .. } | ComponentKind::Jfet { .. } => {
            Vec2::new(112.0_f32, 86.0_f32)
        }
        ComponentKind::ControlledVoltage { .. }
        | ComponentKind::ControlledCurrent { .. }
        | ComponentKind::Switch { .. } => Vec2::new(124.0_f32, 80.0_f32),
        ComponentKind::VoltageSource(_) | ComponentKind::CurrentSource(_) => {
            Vec2::new(98.0_f32, 92.0_f32)
        }
        _ => match orientation {
            CompOrientation::Horizontal => Vec2::new(116.0_f32, 62.0_f32),
            CompOrientation::Vertical => Vec2::new(94.0_f32, 96.0_f32),
        },
    }
}

fn compute_component_pins(
    comp: &SpiceComponent,
    rect: Rect,
    orientation: CompOrientation,
    nets: &[SpiceNet],
) -> Vec<PlacedPin> {
    let mut out = Vec::with_capacity(comp.pins.len());
    match comp.kind {
        ComponentKind::VoltageSource(_)
        | ComponentKind::CurrentSource(_)
        | ComponentKind::Resistor
        | ComponentKind::Capacitor
        | ComponentKind::Inductor
        | ComponentKind::Diode => {
            if comp.pins.len() >= 2 {
                if orientation == CompOrientation::Vertical {
                    // Put Ground on bottom or Supply on top when applicable.
                    let k0 = nets.get(comp.pins[0].net_idx).map(|n| n.kind);
                    let k1 = nets.get(comp.pins[1].net_idx).map(|n| n.kind);
                    let flip = matches!(k0, Some(NetKind::Ground))
                        || matches!(k1, Some(NetKind::Supply)) && !matches!(k0, Some(NetKind::Supply));
                    let (p0_pos, p0_side, p1_pos, p1_side) = if flip {
                        (
                            Pos2::new(rect.center().x, rect.bottom()),
                            PinSide::Bottom,
                            Pos2::new(rect.center().x, rect.top()),
                            PinSide::Top,
                        )
                    } else {
                        (
                            Pos2::new(rect.center().x, rect.top()),
                            PinSide::Top,
                            Pos2::new(rect.center().x, rect.bottom()),
                            PinSide::Bottom,
                        )
                    };
                    out.push(PlacedPin {
                        pin_idx: 0,
                        net_idx: comp.pins[0].net_idx,
                        pos: p0_pos,
                        side: p0_side,
                    });
                    out.push(PlacedPin {
                        pin_idx: 1,
                        net_idx: comp.pins[1].net_idx,
                        pos: p1_pos,
                        side: p1_side,
                    });
                } else {
                    out.push(PlacedPin {
                        pin_idx: 0,
                        net_idx: comp.pins[0].net_idx,
                        pos: Pos2::new(rect.left(), rect.center().y),
                        side: PinSide::Left,
                    });
                    out.push(PlacedPin {
                        pin_idx: 1,
                        net_idx: comp.pins[1].net_idx,
                        pos: Pos2::new(rect.right(), rect.center().y),
                        side: PinSide::Right,
                    });
                }
            }
        }
        ComponentKind::Bjt { .. } | ComponentKind::Mosfet { .. } | ComponentKind::Jfet { .. } => {
            // Pin 0 = C/D (top-right), Pin 1 = B/G (left), Pin 2 = E/S (bottom-right), Pin 3 = B/S (right-center)
            if let Some(p0) = comp.pins.first() {
                out.push(PlacedPin {
                    pin_idx: 0,
                    net_idx: p0.net_idx,
                    pos: Pos2::new(rect.right() - 22.0_f32, rect.top()),
                    side: PinSide::Top,
                });
            }
            if let Some(p1) = comp.pins.get(1) {
                out.push(PlacedPin {
                    pin_idx: 1,
                    net_idx: p1.net_idx,
                    pos: Pos2::new(rect.left(), rect.center().y),
                    side: PinSide::Left,
                });
            }
            if let Some(p2) = comp.pins.get(2) {
                out.push(PlacedPin {
                    pin_idx: 2,
                    net_idx: p2.net_idx,
                    pos: Pos2::new(rect.right() - 22.0_f32, rect.bottom()),
                    side: PinSide::Bottom,
                });
            }
            if let Some(p3) = comp.pins.get(3) {
                out.push(PlacedPin {
                    pin_idx: 3,
                    net_idx: p3.net_idx,
                    pos: Pos2::new(rect.right(), rect.center().y),
                    side: PinSide::Right,
                });
            }
        }
        ComponentKind::ControlledVoltage { .. }
        | ComponentKind::ControlledCurrent { .. }
        | ComponentKind::Switch { .. } => {
            if comp.pins.len() >= 4 {
                // Output pins on right, control pins on left
                out.push(PlacedPin {
                    pin_idx: 0,
                    net_idx: comp.pins[0].net_idx,
                    pos: Pos2::new(rect.right(), rect.top() + rect.height() * 0.28_f32),
                    side: PinSide::Right,
                });
                out.push(PlacedPin {
                    pin_idx: 1,
                    net_idx: comp.pins[1].net_idx,
                    pos: Pos2::new(rect.right(), rect.top() + rect.height() * 0.72_f32),
                    side: PinSide::Right,
                });
                out.push(PlacedPin {
                    pin_idx: 2,
                    net_idx: comp.pins[2].net_idx,
                    pos: Pos2::new(rect.left(), rect.top() + rect.height() * 0.28_f32),
                    side: PinSide::Left,
                });
                out.push(PlacedPin {
                    pin_idx: 3,
                    net_idx: comp.pins[3].net_idx,
                    pos: Pos2::new(rect.left(), rect.top() + rect.height() * 0.72_f32),
                    side: PinSide::Left,
                });
            } else if comp.pins.len() >= 2 {
                out.push(PlacedPin {
                    pin_idx: 0,
                    net_idx: comp.pins[0].net_idx,
                    pos: Pos2::new(rect.left(), rect.center().y),
                    side: PinSide::Left,
                });
                out.push(PlacedPin {
                    pin_idx: 1,
                    net_idx: comp.pins[1].net_idx,
                    pos: Pos2::new(rect.right(), rect.center().y),
                    side: PinSide::Right,
                });
            }
        }
        ComponentKind::Subcircuit => {
            let mut top_idx = Vec::new();
            let mut bot_idx = Vec::new();
            let mut sig_idx = Vec::new();
            for (pi, pin) in comp.pins.iter().enumerate() {
                match nets.get(pin.net_idx).map(|n| n.kind) {
                    Some(NetKind::Supply) => top_idx.push(pi),
                    Some(NetKind::Ground) => bot_idx.push(pi),
                    _ => sig_idx.push(pi),
                }
            }
            let left_count = sig_idx.len().div_ceil(2);
            let left_pins = &sig_idx[..left_count.min(sig_idx.len())];
            let right_pins = &sig_idx[left_count.min(sig_idx.len())..];

            let mut map: HashMap<usize, PlacedPin> = HashMap::new();
            for (k, &pi) in top_idx.iter().enumerate() {
                let frac = (k as f32 + 1.0_f32) / (top_idx.len() as f32 + 1.0_f32);
                map.insert(
                    pi,
                    PlacedPin {
                        pin_idx: pi,
                        net_idx: comp.pins[pi].net_idx,
                        pos: Pos2::new(rect.left() + rect.width() * frac, rect.top()),
                        side: PinSide::Top,
                    },
                );
            }
            for (k, &pi) in bot_idx.iter().enumerate() {
                let frac = (k as f32 + 1.0_f32) / (bot_idx.len() as f32 + 1.0_f32);
                map.insert(
                    pi,
                    PlacedPin {
                        pin_idx: pi,
                        net_idx: comp.pins[pi].net_idx,
                        pos: Pos2::new(rect.left() + rect.width() * frac, rect.bottom()),
                        side: PinSide::Bottom,
                    },
                );
            }
            let body_top = rect.top() + 26.0_f32;
            let body_h = (rect.height() - 34.0_f32).max(20.0_f32);
            for (k, &pi) in left_pins.iter().enumerate() {
                let frac = (k as f32 + 0.5_f32) / (left_pins.len().max(1) as f32);
                map.insert(
                    pi,
                    PlacedPin {
                        pin_idx: pi,
                        net_idx: comp.pins[pi].net_idx,
                        pos: Pos2::new(rect.left(), body_top + body_h * frac),
                        side: PinSide::Left,
                    },
                );
            }
            for (k, &pi) in right_pins.iter().enumerate() {
                let frac = (k as f32 + 0.5_f32) / (right_pins.len().max(1) as f32);
                map.insert(
                    pi,
                    PlacedPin {
                        pin_idx: pi,
                        net_idx: comp.pins[pi].net_idx,
                        pos: Pos2::new(rect.right(), body_top + body_h * frac),
                        side: PinSide::Right,
                    },
                );
            }
            for pi in 0..comp.pins.len() {
                if let Some(pp) = map.remove(&pi) {
                    out.push(pp);
                }
            }
        }
    }
    out
}

fn pin_lead_out(pos: Pos2, side: PinSide, len: f32) -> Pos2 {
    match side {
        PinSide::Left => Pos2::new(pos.x - len, pos.y),
        PinSide::Right => Pos2::new(pos.x + len, pos.y),
        PinSide::Top => Pos2::new(pos.x, pos.y - len),
        PinSide::Bottom => Pos2::new(pos.x, pos.y + len),
    }
}

fn route_signal_net(
    net_idx: usize,
    pins: &[(usize, Pos2, PinSide)],
    channel_slot: usize,
) -> RoutedNet {
    if pins.is_empty() {
        return RoutedNet {
            net_idx,
            segments: Vec::new(),
            junctions: Vec::new(),
            stubs: Vec::new(),
            rail_bar: None,
            label_pos: None,
            bounds: None,
        };
    }
    if pins.len() == 1 {
        let (_, pos, side) = pins[0];
        let tip = pin_lead_out(pos, side, 20.0_f32);
        return RoutedNet {
            net_idx,
            segments: vec![[pos, tip]],
            junctions: Vec::new(),
            stubs: Vec::new(),
            rail_bar: None,
            label_pos: Some(tip),
            bounds: None,
        };
    }

    let channel_nudge = ((channel_slot % 7) as f32 - 3.0_f32) * 8.0_f32;
    let lead_len = 14.0_f32;

    if pins.len() == 2 {
        let (_, p0, s0) = pins[0];
        let (_, p1, s1) = pins[1];
        let a = pin_lead_out(p0, s0, lead_len);
        let b = pin_lead_out(p1, s1, lead_len);
        let mut segments = vec![[p0, a], [p1, b]];

        if (a.y - b.y).abs() < 2.0_f32 {
            segments.push([a, b]);
            let label = Pos2::new((a.x + b.x) * 0.5_f32, a.y - 9.0_f32);
            return RoutedNet {
                net_idx,
                segments,
                junctions: Vec::new(),
                stubs: Vec::new(),
                rail_bar: None,
                label_pos: Some(label),
                bounds: None,
            };
        }

        let mid_x = (a.x + b.x) * 0.5_f32 + channel_nudge;
        let c0 = Pos2::new(mid_x, a.y);
        let c1 = Pos2::new(mid_x, b.y);
        segments.push([a, c0]);
        segments.push([c0, c1]);
        segments.push([c1, b]);
        let label = Pos2::new(mid_x, (a.y + b.y) * 0.5_f32);
        return RoutedNet {
            net_idx,
            segments,
            junctions: Vec::new(),
            stubs: Vec::new(),
            rail_bar: None,
            label_pos: Some(label),
            bounds: None,
        };
    }

    // 3+ pin signal net: compute clean vertical trunk channel + orthogonal branches + junction dots.
    let mut leads: Vec<Pos2> = Vec::with_capacity(pins.len());
    let mut segments = Vec::new();
    let mut sum_x = 0.0_f32;
    let mut min_y = f32::INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for &(_, pos, side) in pins {
        let lead = pin_lead_out(pos, side, lead_len);
        segments.push([pos, lead]);
        sum_x += lead.x;
        min_y = min_y.min(lead.y);
        max_y = max_y.max(lead.y);
        leads.push(lead);
    }

    let trunk_x = sum_x / (leads.len() as f32) + channel_nudge;
    if (max_y - min_y).abs() < 2.0_f32 {
        let min_x = leads.iter().map(|p| p.x).fold(f32::INFINITY, f32::min);
        let max_x = leads.iter().map(|p| p.x).fold(f32::NEG_INFINITY, f32::max);
        let y = min_y;
        segments.push([Pos2::new(min_x, y), Pos2::new(max_x, y)]);
        let junctions: Vec<Pos2> = leads
            .iter()
            .copied()
            .filter(|p| (p.x - min_x).abs() > 2.0_f32 && (p.x - max_x).abs() > 2.0_f32)
            .collect();
        return RoutedNet {
            net_idx,
            segments,
            junctions,
            stubs: Vec::new(),
            rail_bar: None,
            label_pos: Some(Pos2::new((min_x + max_x) * 0.5_f32, y - 9.0_f32)),
            bounds: None,
        };
    }

    segments.push([Pos2::new(trunk_x, min_y), Pos2::new(trunk_x, max_y)]);
    let mut junctions = Vec::new();
    for lead in &leads {
        let tap = Pos2::new(trunk_x, lead.y);
        segments.push([*lead, tap]);
        if (lead.y - min_y).abs() > 1.5_f32 && (lead.y - max_y).abs() > 1.5_f32 {
            junctions.push(tap);
        }
    }
    // Also add junction dots if multiple pins share the exact same y endpoint on the trunk.
    for endpoint_y in [min_y, max_y] {
        let count = leads
            .iter()
            .filter(|p| (p.y - endpoint_y).abs() <= 1.5_f32)
            .count();
        if count >= 2 {
            junctions.push(Pos2::new(trunk_x, endpoint_y));
        }
    }

    RoutedNet {
        net_idx,
        segments,
        junctions,
        stubs: Vec::new(),
        rail_bar: None,
        label_pos: Some(Pos2::new(trunk_x, (min_y + max_y) * 0.5_f32)),
        bounds: None,
    }
}

fn estimated_net_pill_world_size(name: &str) -> Vec2 {
    let chars = name.chars().count().clamp(1, 18) as f32;
    Vec2::new(chars * 8.0_f32 + 20.0_f32, 26.0_f32)
}

fn rect_overlap_area(a: Rect, b: Rect) -> f32 {
    let inter = a.intersect(b);
    if inter.is_positive() {
        inter.width() * inter.height()
    } else {
        0.0_f32
    }
}

fn rect_clearance(a: Rect, b: Rect) -> f32 {
    let dx = (a.left() - b.right()).max(b.left() - a.right()).max(0.0_f32);
    let dy = (a.top() - b.bottom()).max(b.top() - a.bottom()).max(0.0_f32);
    dx.hypot(dy)
}

fn resolve_signal_net_label_positions(
    scope: &SpiceScope,
    placed_components: &[PlacedComponent],
    placed_couplings: &[PlacedCoupling],
    routed_nets: &mut [RoutedNet],
) {
    let mut obstacles: Vec<Rect> = Vec::with_capacity(placed_components.len() * 3 + placed_couplings.len() + 8);
    let mut comp_centers: Vec<Pos2> = Vec::with_capacity(placed_components.len());

    // Keep-out regions for every component body + its refdes (top) and value/model (bottom) labels.
    for pc in placed_components {
        comp_centers.push(pc.rect.center());
        obstacles.push(pc.rect.expand2(Vec2::new(8.0_f32, 6.0_f32)));

        if let Some(comp) = scope.components.get(pc.comp_idx) {
            if comp.kind != ComponentKind::Subcircuit {
                let cx = pc.rect.center().x;
                let ref_chars = comp.refdes.chars().count().clamp(1, 18) as f32;
                let ref_w = (ref_chars * 8.4_f32 + 12.0_f32).max(pc.rect.width() * 0.65_f32);
                obstacles.push(Rect::from_min_max(
                    Pos2::new(cx - ref_w * 0.5_f32, pc.rect.top() - 28.0_f32),
                    Pos2::new(cx + ref_w * 0.5_f32, pc.rect.top() + 2.0_f32),
                ));

                if !comp.value.is_empty() {
                    let val_chars = comp.value.chars().count().clamp(1, 18) as f32;
                    let val_w = (val_chars * 7.8_f32 + 16.0_f32).max(pc.rect.width() * 0.65_f32);
                    obstacles.push(Rect::from_min_max(
                        Pos2::new(cx - val_w * 0.5_f32, pc.rect.bottom() - 2.0_f32),
                        Pos2::new(cx + val_w * 0.5_f32, pc.rect.bottom() + 28.0_f32),
                    ));
                }
            }
        }
    }

    // Keep-out regions for K-transformer coupling badges.
    for kc in placed_couplings {
        let badge_sz = scope
            .couplings
            .get(kc.coupling_idx)
            .map(|k| estimated_net_pill_world_size(&k.badge_label))
            .unwrap_or(Vec2::new(92.0_f32, 26.0_f32));
        obstacles.push(Rect::from_center_size(kc.badge_pos, badge_sz));
    }

    // Keep-out regions for bus rail pills and local ground/supply stubs.
    for rn in routed_nets.iter() {
        let net_name = scope
            .nets
            .get(rn.net_idx)
            .map(|n| n.name.as_str())
            .unwrap_or("");
        if rn.rail_bar.is_some() {
            if let Some(lp) = rn.label_pos {
                let tag_sz = estimated_net_pill_world_size(&format!("⏚ {net_name}"));
                obstacles.push(Rect::from_center_size(lp, tag_sz));
            }
        }
        for stub in &rn.stubs {
            match stub.kind {
                RailStubKind::GroundSymbol => {
                    obstacles.push(Rect::from_min_max(
                        Pos2::new(stub.end_pos.x - 14.0_f32, stub.pin_pos.y.min(stub.end_pos.y)),
                        Pos2::new(stub.end_pos.x + 14.0_f32, stub.end_pos.y + 16.0_f32),
                    ));
                }
                RailStubKind::SupplyTag => {
                    let tag_sz = estimated_net_pill_world_size(net_name);
                    obstacles.push(Rect::from_center_size(
                        Pos2::new(stub.end_pos.x, stub.end_pos.y - 12.0_f32),
                        tag_sz,
                    ));
                }
            }
        }
    }

    // Place named signal nets first so they claim the cleanest open wire spans,
    // followed by anonymous nets (e.g. N001) so selected/hovered nets stay clear too.
    let mut order: Vec<usize> = routed_nets
        .iter()
        .enumerate()
        .filter(|(_, rn)| rn.rail_bar.is_none() && rn.label_pos.is_some())
        .map(|(idx, _)| idx)
        .collect();
    order.sort_by_key(|&ri| {
        let is_anon = scope
            .nets
            .get(routed_nets[ri].net_idx)
            .is_some_and(|n| looks_anonymous_net(&n.name));
        (is_anon, ri)
    });

    let mut placed_pill_rects: Vec<Rect> = Vec::with_capacity(order.len());
    const COMPASS: [(f32, f32); 8] = [
        (1.0, 0.0),
        (-1.0, 0.0),
        (0.0, -1.0),
        (0.0, 1.0),
        (0.707, -0.707),
        (-0.707, -0.707),
        (0.707, 0.707),
        (-0.707, 0.707),
    ];

    for ri in order {
        let Some(anchor) = routed_nets[ri].label_pos else {
            continue;
        };
        let net_name = scope
            .nets
            .get(routed_nets[ri].net_idx)
            .map(|n| n.name.as_str())
            .unwrap_or("");
        let pill_size = estimated_net_pill_world_size(net_name);

        let mut candidates: Vec<(Pos2, f32)> = Vec::with_capacity(64);
        candidates.push((anchor, 0.0_f32));

        // Sample points along each routed segment of this net (skipping tiny pin stubs).
        for &[a, b] in &routed_nets[ri].segments {
            let len = a.distance(b);
            if len < 14.0_f32 {
                continue;
            }
            let steps = (((len - 16.0_f32).max(0.0_f32) / 42.0_f32).ceil() as usize).clamp(1, 11);
            let is_horiz = (a.y - b.y).abs() <= 1.0_f32;
            let is_vert = (a.x - b.x).abs() <= 1.0_f32;
            for si in 0..steps {
                let t = if steps == 1 {
                    0.5_f32
                } else {
                    0.14_f32 + 0.72_f32 * (si as f32 / (steps - 1) as f32)
                };
                let pt = Pos2::new(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t);
                if is_horiz {
                    candidates.push((Pos2::new(pt.x, pt.y - 13.0_f32), 1.5_f32));
                    candidates.push((Pos2::new(pt.x, pt.y + 13.0_f32), 2.5_f32));
                    candidates.push((pt, 4.5_f32));
                } else if is_vert {
                    candidates.push((pt, 1.0_f32));
                    candidates.push((Pos2::new(pt.x + pill_size.x * 0.5_f32 + 7.0_f32, pt.y), 3.0_f32));
                    candidates.push((Pos2::new(pt.x - pill_size.x * 0.5_f32 - 7.0_f32, pt.y), 3.0_f32));
                } else {
                    candidates.push((pt, 2.0_f32));
                }
            }
        }

        // Direct escape candidates just outside any obstacle intersecting the default anchor.
        let anchor_rect = Rect::from_center_size(anchor, pill_size);
        let hw = pill_size.x * 0.5_f32 + 6.0_f32;
        let hh = pill_size.y * 0.5_f32 + 6.0_f32;
        for &obs in obstacles.iter().chain(placed_pill_rects.iter()) {
            if obs.intersects(anchor_rect) {
                candidates.push((Pos2::new(obs.right() + hw, anchor.y), 5.5_f32));
                candidates.push((Pos2::new(obs.left() - hw, anchor.y), 5.5_f32));
                candidates.push((Pos2::new(anchor.x, obs.top() - hh), 6.0_f32));
                candidates.push((Pos2::new(anchor.x, obs.bottom() + hh), 6.0_f32));
                candidates.push((Pos2::new(obs.right() + hw, obs.top() - hh), 7.5_f32));
                candidates.push((Pos2::new(obs.right() + hw, obs.bottom() + hh), 7.5_f32));
                candidates.push((Pos2::new(obs.left() - hw, obs.top() - hh), 7.5_f32));
                candidates.push((Pos2::new(obs.left() - hw, obs.bottom() + hh), 7.5_f32));
            }
        }

        // Radial fallback offsets around the anchor for dense neighborhoods.
        for radius in [26.0_f32, 46.0_f32, 68.0_f32, 96.0_f32] {
            for (ux, uy) in COMPASS {
                candidates.push((
                    Pos2::new(anchor.x + ux * radius * 1.35_f32, anchor.y + uy * radius),
                    9.0_f32,
                ));
            }
        }

        let mut best_pos = anchor;
        let mut best_score = f32::INFINITY;

        for (pos, base_penalty) in candidates {
            let cand_rect = Rect::from_center_size(pos, pill_size);

            let mut comp_overlap = 0.0_f32;
            let mut min_obs_clearance = f32::INFINITY;
            for &obs in &obstacles {
                let area = rect_overlap_area(cand_rect, obs);
                if area > 0.0_f32 {
                    comp_overlap += area;
                    min_obs_clearance = 0.0_f32;
                } else {
                    min_obs_clearance = min_obs_clearance.min(rect_clearance(cand_rect, obs));
                }
            }

            let mut pill_overlap = 0.0_f32;
            for &pr in &placed_pill_rects {
                pill_overlap += rect_overlap_area(cand_rect, pr);
            }

            let wire_dist = routed_nets[ri]
                .segments
                .iter()
                .map(|&[a, b]| dist_point_to_segment(pos, a, b))
                .fold(f32::INFINITY, f32::min);
            let wire_dist = if wire_dist.is_finite() { wire_dist } else { 0.0_f32 };
            let anchor_dist = pos.distance(anchor);

            let score = if comp_overlap > 0.0_f32 || pill_overlap > 0.0_f32 {
                1_000_000.0_f32
                    + comp_overlap * 40.0_f32
                    + pill_overlap * 25.0_f32
                    + wire_dist * 4.0_f32
                    + anchor_dist * 0.5_f32
            } else {
                let min_center_dist = comp_centers
                    .iter()
                    .map(|&c| pos.distance(c))
                    .fold(f32::INFINITY, f32::min);
                let center_penalty = if min_center_dist.is_finite() {
                    140.0_f32 / min_center_dist.max(24.0_f32)
                } else {
                    0.0_f32
                };
                let clearance_penalty = if min_obs_clearance < 10.0_f32 {
                    (10.0_f32 - min_obs_clearance) * 1.2_f32
                } else {
                    0.0_f32
                };
                let junction_penalty = if routed_nets[ri]
                    .junctions
                    .iter()
                    .any(|&j| cand_rect.expand(2.0_f32).contains(j))
                {
                    8.0_f32
                } else {
                    0.0_f32
                };
                base_penalty
                    + wire_dist * 2.5_f32
                    + anchor_dist * 0.16_f32
                    + clearance_penalty
                    + center_penalty
                    + junction_penalty
            };

            if score < best_score {
                best_score = score;
                best_pos = pos;
            }
        }

        routed_nets[ri].label_pos = Some(best_pos);
        placed_pill_rects.push(Rect::from_center_size(best_pos, pill_size));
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

#[derive(Default)]
struct SpiceGalleyCache {
    ppp_bits: u32,
    frame_seq: u64,
    by_font: HashMap<u32, (u64, HashMap<String, Arc<egui::Galley>>)>,
    total_entries: usize,
}

impl SpiceGalleyCache {
    fn begin_frame(&mut self, ppp_bits: u32) {
        self.frame_seq = self.frame_seq.wrapping_add(1);
        if self.ppp_bits != ppp_bits {
            self.by_font.clear();
            self.total_entries = 0;
            self.ppp_bits = ppp_bits;
            return;
        }
        if self.total_entries > MAX_SPICE_GALLEYS {
            let prev_frame = self.frame_seq.wrapping_sub(1);
            let mut kept = 0usize;
            self.by_font.retain(|_, (last_used, map)| {
                if *last_used == prev_frame {
                    kept += map.len();
                    true
                } else {
                    false
                }
            });
            self.total_entries = kept;
            if self.total_entries > MAX_SPICE_GALLEYS {
                self.by_font.clear();
                self.total_entries = 0;
            }
        }
    }

    fn layout_mono(
        &mut self,
        painter: &egui::Painter,
        text: &str,
        font_px: f32,
    ) -> Arc<egui::Galley> {
        let font_key = font_px.to_bits();
        let frame_seq = self.frame_seq;
        if let Some((last_used, map)) = self.by_font.get_mut(&font_key) {
            *last_used = frame_seq;
            if let Some(cached) = map.get(text) {
                return Arc::clone(cached);
            }
        }
        if self.total_entries >= MAX_SPICE_GALLEYS * 2 {
            self.by_font
                .retain(|_, (last_used, _)| *last_used == frame_seq);
            self.total_entries = self.by_font.values().map(|(_, m)| m.len()).sum();
            if self.total_entries >= MAX_SPICE_GALLEYS * 2 {
                self.by_font.clear();
                self.total_entries = 0;
            }
        }
        let galley = painter.layout_no_wrap(
            text.to_owned(),
            FontId::monospace(font_px),
            Color32::PLACEHOLDER,
        );
        let (last_used, map) = self
            .by_font
            .entry(font_key)
            .or_insert_with(|| (frame_seq, HashMap::new()));
        *last_used = frame_seq;
        map.insert(text.to_owned(), Arc::clone(&galley));
        self.total_entries += 1;
        galley
    }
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
            zoomable: true,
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
                        p.muted.gamma_multiply(0.45_f32)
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
                        p.muted.gamma_multiply(0.38_f32)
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
        let pill_max_w = if scope_count > 1 {
            (canvas_rect.width() - 308.0_f32).clamp(180.0_f32, 560.0_f32)
        } else {
            (canvas_rect.width() - 308.0_f32).clamp(160.0_f32, 420.0_f32)
        };
        let pill_max_h = if scope_count > 1 { 52.0_f32 } else { 32.0_f32 };
        let pill_rect = Rect::from_min_size(
            canvas_rect.left_top() + Vec2::new(12.0_f32, 10.0_f32),
            Vec2::new(pill_max_w, pill_max_h),
        );
        let bg = floating_glass_bg(p, dark);
        let mut next_scope = self.netlist.active_scope;
        let title_max_chars = if scope_count > 1 {
            ((pill_max_w - 190.0_f32) / 7.0_f32)
                .floor()
                .clamp(18.0_f32, 36.0_f32) as usize
        } else {
            ((pill_max_w - 28.0_f32) / 7.0_f32)
                .floor()
                .clamp(16.0_f32, 46.0_f32) as usize
        };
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
                                    RichText::new(title_display.as_ref())
                                        .size(12.0_f32)
                                        .strong()
                                        .color(p.ink_on(p.text, bg)),
                                )
                                .wrap_mode(egui::TextWrapMode::Extend)
                                .selectable(false),
                            );
                            if title_truncated {
                                resp.on_hover_text(&self.netlist.title);
                            }
                        };

                        if scope_count <= 1 {
                            ui.horizontal(|ui| {
                                draw_title(ui);
                            });
                        } else {
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing = Vec2::new(6.0_f32, 2.0_f32);
                                draw_title(ui);
                                ui.separator();
                                for (si, scope) in self.netlist.scopes.iter().enumerate() {
                                    let active = si == next_scope;
                                    let sname = truncate_chars_cow(&scope.name, 16);
                                    if ui
                                        .add(
                                            egui::Button::new(
                                                RichText::new(sname.as_ref())
                                                    .monospace()
                                                    .size(10.5_f32)
                                                    .color(if active {
                                                        p.ink_on(p.accent, bg)
                                                    } else {
                                                        p.muted
                                                    }),
                                            )
                                            .small()
                                            .selected(active),
                                        )
                                        .clicked()
                                    {
                                        next_scope = si;
                                    }
                                }
                            });
                        }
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

        let card_w = 276.0_f32.min((canvas_rect.width() - 24.0_f32).max(160.0_f32));
        let card_max_h = (canvas_rect.height() - 80.0_f32).max(140.0_f32);
        let card_rect = Rect::from_min_size(
            Pos2::new(
                canvas_rect.right() - card_w - 12.0_f32,
                canvas_rect.top() + 12.0_f32,
            ),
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
                                                RichText::new(&comp.refdes)
                                                    .monospace()
                                                    .size(14.0_f32)
                                                    .strong()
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
                                            RichText::new(&comp.value)
                                                .monospace()
                                                .size(12.0_f32)
                                                .strong()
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
                                        RichText::new(format!(
                                            "Connected Nodes ({})",
                                            comp.pins.len()
                                        ))
                                        .size(11.5_f32)
                                        .strong()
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
                                                RichText::new(&net.name)
                                                    .monospace()
                                                    .size(14.0_f32)
                                                    .strong()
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
                                        RichText::new(format!(
                                            "Connected Pins ({})",
                                            net.pins.len()
                                        ))
                                        .size(11.5_f32)
                                        .strong()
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
                                                RichText::new(&k.refdes)
                                                    .monospace()
                                                    .size(14.0_f32)
                                                    .strong()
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
                                        RichText::new("Coupled Inductors")
                                            .size(11.5_f32)
                                            .strong()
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
                                                RichText::new(format!(
                                                    "Electrical Nets ({})",
                                                    scope.nets.len()
                                                ))
                                                .size(13.0_f32)
                                                .strong()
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
        let hud_max_w = (canvas_rect.width() - 24.0_f32).clamp(220.0_f32, 640.0_f32);
        let hud_h = 34.0_f32;
        let hud_anchor = Rect::from_min_size(
            Pos2::new(
                canvas_rect.center().x - hud_max_w * 0.5_f32,
                canvas_rect.bottom() - hud_h - 12.0_f32,
            ),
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
                                            RichText::new(format!("{zoom_pct}%"))
                                                .monospace()
                                                .size(11.5_f32)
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
                                if ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new(format!("Nets ({net_count})"))
                                                .size(11.5_f32)
                                                .color(if nets_active {
                                                    p.ink_on(p.accent, bg)
                                                } else {
                                                    p.ink_on(p.text, bg)
                                                }),
                                        )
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
// Electrical Schematic Symbol Drawing (`egui::Painter`)
// ============================================================================

#[allow(clippy::too_many_arguments)]
fn paint_component_symbol(
    painter: &egui::Painter,
    galleys: &mut SpiceGalleyCache,
    comp: &SpiceComponent,
    placed: &PlacedComponent,
    sr: Rect,
    to_screen: &impl Fn(Pos2) -> Pos2,
    scale: f32,
    scale_sqrt: f32,
    color: Color32,
    p: theme::Palette,
    dark: bool,
    dimmed: bool,
) {
    let w = (1.7_f32 * scale_sqrt).clamp(1.1_f32, 2.8_f32);
    let stroke = Stroke::new(w, color);
    let cx = sr.center().x;
    let cy = sr.center().y;

    match comp.kind {
        ComponentKind::Resistor => {
            if placed.orientation == CompOrientation::Horizontal {
                let x0 = sr.left();
                let x1 = sr.right();
                let zx0 = cx - sr.width() * 0.28_f32;
                let zx1 = cx + sr.width() * 0.28_f32;
                let amp = sr.height() * 0.20_f32;
                let peaks = 6usize;
                let mut pts = Vec::with_capacity(peaks + 4);
                pts.push(Pos2::new(x0, cy));
                pts.push(Pos2::new(zx0, cy));
                for i in 0..peaks {
                    let frac = (i as f32 + 0.5_f32) / (peaks as f32);
                    let px = zx0 + (zx1 - zx0) * frac;
                    let py = cy + if i % 2 == 0 { -amp } else { amp };
                    pts.push(Pos2::new(px, py));
                }
                pts.push(Pos2::new(zx1, cy));
                pts.push(Pos2::new(x1, cy));
                painter.add(Shape::line(pts, stroke));
            } else {
                let y0 = sr.top();
                let y1 = sr.bottom();
                let zy0 = cy - sr.height() * 0.28_f32;
                let zy1 = cy + sr.height() * 0.28_f32;
                let amp = sr.width() * 0.16_f32;
                let peaks = 6usize;
                let mut pts = Vec::with_capacity(peaks + 4);
                pts.push(Pos2::new(cx, y0));
                pts.push(Pos2::new(cx, zy0));
                for i in 0..peaks {
                    let frac = (i as f32 + 0.5_f32) / (peaks as f32);
                    let py = zy0 + (zy1 - zy0) * frac;
                    let px = cx + if i % 2 == 0 { -amp } else { amp };
                    pts.push(Pos2::new(px, py));
                }
                pts.push(Pos2::new(cx, zy1));
                pts.push(Pos2::new(cx, y1));
                painter.add(Shape::line(pts, stroke));
            }
        }
        ComponentKind::Capacitor => {
            if placed.orientation == CompOrientation::Horizontal {
                let gap = (sr.width() * 0.06_f32).clamp(3.0_f32, 9.0_f32);
                let plate_h = sr.height() * 0.30_f32;
                painter.line_segment([Pos2::new(sr.left(), cy), Pos2::new(cx - gap, cy)], stroke);
                painter.line_segment([Pos2::new(cx + gap, cy), Pos2::new(sr.right(), cy)], stroke);
                let plate_stroke = Stroke::new(w * 1.25_f32, color);
                painter.line_segment(
                    [Pos2::new(cx - gap, cy - plate_h), Pos2::new(cx - gap, cy + plate_h)],
                    plate_stroke,
                );
                painter.line_segment(
                    [Pos2::new(cx + gap, cy - plate_h), Pos2::new(cx + gap, cy + plate_h)],
                    plate_stroke,
                );
            } else {
                let gap = (sr.height() * 0.06_f32).clamp(3.0_f32, 9.0_f32);
                let plate_w = sr.width() * 0.24_f32;
                painter.line_segment([Pos2::new(cx, sr.top()), Pos2::new(cx, cy - gap)], stroke);
                painter.line_segment([Pos2::new(cx, cy + gap), Pos2::new(cx, sr.bottom())], stroke);
                let plate_stroke = Stroke::new(w * 1.25_f32, color);
                painter.line_segment(
                    [Pos2::new(cx - plate_w, cy - gap), Pos2::new(cx + plate_w, cy - gap)],
                    plate_stroke,
                );
                painter.line_segment(
                    [Pos2::new(cx - plate_w, cy + gap), Pos2::new(cx + plate_w, cy + gap)],
                    plate_stroke,
                );
            }
        }
        ComponentKind::Inductor => {
            let coils = 4usize;
            if placed.orientation == CompOrientation::Horizontal {
                let lx0 = cx - sr.width() * 0.32_f32;
                let lx1 = cx + sr.width() * 0.32_f32;
                painter.line_segment([Pos2::new(sr.left(), cy), Pos2::new(lx0, cy)], stroke);
                painter.line_segment([Pos2::new(lx1, cy), Pos2::new(sr.right(), cy)], stroke);
                let r = (lx1 - lx0) / (2.0_f32 * coils as f32);
                let arc_unit = inductor_horiz_arc_unit();
                let mut pts = Vec::with_capacity(coils * arc_unit.len() + 1);
                for c in 0..coils {
                    let acx = lx0 + r * (2.0_f32 * c as f32 + 1.0_f32);
                    for &(cos_a, sin_a) in arc_unit {
                        pts.push(Pos2::new(acx + r * cos_a, cy - r * 1.15_f32 * sin_a));
                    }
                }
                painter.add(Shape::line(pts, stroke));
            } else {
                let ly0 = cy - sr.height() * 0.32_f32;
                let ly1 = cy + sr.height() * 0.32_f32;
                painter.line_segment([Pos2::new(cx, sr.top()), Pos2::new(cx, ly0)], stroke);
                painter.line_segment([Pos2::new(cx, ly1), Pos2::new(cx, sr.bottom())], stroke);
                let r = (ly1 - ly0) / (2.0_f32 * coils as f32);
                let arc_unit = inductor_vert_arc_unit();
                let mut pts = Vec::with_capacity(coils * arc_unit.len() + 1);
                for c in 0..coils {
                    let acy = ly0 + r * (2.0_f32 * c as f32 + 1.0_f32);
                    for &(cos_a, sin_a) in arc_unit {
                        pts.push(Pos2::new(cx + r * 1.15_f32 * cos_a, acy + r * sin_a));
                    }
                }
                painter.add(Shape::line(pts, stroke));
            }
        }
        ComponentKind::Diode => {
            if placed.orientation == CompOrientation::Horizontal {
                let half = sr.width() * 0.14_f32;
                let tri_h = sr.height() * 0.24_f32;
                painter.line_segment([Pos2::new(sr.left(), cy), Pos2::new(cx - half, cy)], stroke);
                painter.line_segment([Pos2::new(cx + half, cy), Pos2::new(sr.right(), cy)], stroke);
                let tri = vec![
                    Pos2::new(cx - half, cy - tri_h),
                    Pos2::new(cx - half, cy + tri_h),
                    Pos2::new(cx + half, cy),
                ];
                painter.add(Shape::convex_polygon(
                    tri,
                    color.gamma_multiply(0.24_f32),
                    stroke,
                ));
                painter.line_segment(
                    [Pos2::new(cx + half, cy - tri_h), Pos2::new(cx + half, cy + tri_h)],
                    Stroke::new(w * 1.3_f32, color),
                );
            } else {
                let half = sr.height() * 0.14_f32;
                let tri_w = sr.width() * 0.20_f32;
                painter.line_segment([Pos2::new(cx, sr.top()), Pos2::new(cx, cy - half)], stroke);
                painter.line_segment([Pos2::new(cx, cy + half), Pos2::new(cx, sr.bottom())], stroke);
                let tri = vec![
                    Pos2::new(cx - tri_w, cy - half),
                    Pos2::new(cx + tri_w, cy - half),
                    Pos2::new(cx, cy + half),
                ];
                painter.add(Shape::convex_polygon(
                    tri,
                    color.gamma_multiply(0.24_f32),
                    stroke,
                ));
                painter.line_segment(
                    [Pos2::new(cx - tri_w, cy + half), Pos2::new(cx + tri_w, cy + half)],
                    Stroke::new(w * 1.3_f32, color),
                );
            }
        }
        ComponentKind::VoltageSource(wf) => {
            let r = (sr.width().min(sr.height()) * 0.30_f32).max(10.0_f32);
            painter.line_segment([Pos2::new(cx, sr.top()), Pos2::new(cx, cy - r)], stroke);
            painter.line_segment([Pos2::new(cx, cy + r), Pos2::new(cx, sr.bottom())], stroke);
            painter.circle_filled(
                Pos2::new(cx, cy),
                r,
                p.panel.lerp_to_gamma(p.blue, if dark { 0.16 } else { 0.08 }),
            );
            painter.circle_stroke(Pos2::new(cx, cy), r, stroke);
            match wf {
                SourceWaveform::Sin | SourceWaveform::Ac => {
                    let unit = sine_source_unit();
                    let mut wave = Vec::with_capacity(unit.len());
                    for &(ux, uy) in unit {
                        wave.push(Pos2::new(cx + r * ux, cy - r * uy));
                    }
                    painter.add(Shape::line(wave, Stroke::new(w * 0.9_f32, color)));
                }
                SourceWaveform::Pulse => {
                    let s = r * 0.45_f32;
                    let pts = vec![
                        Pos2::new(cx - s, cy + s * 0.55_f32),
                        Pos2::new(cx - s * 0.35_f32, cy + s * 0.55_f32),
                        Pos2::new(cx - s * 0.35_f32, cy - s * 0.55_f32),
                        Pos2::new(cx + s * 0.35_f32, cy - s * 0.55_f32),
                        Pos2::new(cx + s * 0.35_f32, cy + s * 0.55_f32),
                        Pos2::new(cx + s, cy + s * 0.55_f32),
                    ];
                    painter.add(Shape::line(pts, Stroke::new(w * 0.9_f32, color)));
                }
                _ => {
                    // Classic `+` and `−` polarity marks.
                    let m = r * 0.24_f32;
                    let py_plus = cy - r * 0.40_f32;
                    let py_minus = cy + r * 0.44_f32;
                    painter.line_segment(
                        [Pos2::new(cx - m, py_plus), Pos2::new(cx + m, py_plus)],
                        Stroke::new(w * 0.9_f32, color),
                    );
                    painter.line_segment(
                        [Pos2::new(cx, py_plus - m), Pos2::new(cx, py_plus + m)],
                        Stroke::new(w * 0.9_f32, color),
                    );
                    painter.line_segment(
                        [Pos2::new(cx - m, py_minus), Pos2::new(cx + m, py_minus)],
                        Stroke::new(w * 0.9_f32, color),
                    );
                }
            }
        }
        ComponentKind::CurrentSource(_) => {
            let r = (sr.width().min(sr.height()) * 0.30_f32).max(10.0_f32);
            painter.line_segment([Pos2::new(cx, sr.top()), Pos2::new(cx, cy - r)], stroke);
            painter.line_segment([Pos2::new(cx, cy + r), Pos2::new(cx, sr.bottom())], stroke);
            painter.circle_filled(
                Pos2::new(cx, cy),
                r,
                p.panel.lerp_to_gamma(p.teal, if dark { 0.16 } else { 0.08 }),
            );
            painter.circle_stroke(Pos2::new(cx, cy), r, stroke);
            let top = Pos2::new(cx, cy - r * 0.52_f32);
            let bot = Pos2::new(cx, cy + r * 0.52_f32);
            painter.line_segment([top, bot], Stroke::new(w * 0.95_f32, color));
            paint_arrowhead(painter, bot, Vec2::new(0.0, 1.0), r * 0.42_f32, color);
        }
        ComponentKind::Bjt { is_pnp } => {
            let r = (sr.width().min(sr.height()) * 0.34_f32).max(12.0_f32);
            painter.circle_stroke(
                Pos2::new(cx + r * 0.1_f32, cy),
                r,
                Stroke::new(w * 0.7_f32, color.gamma_multiply(0.55_f32)),
            );
            let base_x = cx - r * 0.32_f32;
            let bar_h = r * 0.62_f32;
            // Base lead + vertical bar.
            painter.line_segment([Pos2::new(sr.left(), cy), Pos2::new(base_x, cy)], stroke);
            painter.line_segment(
                [Pos2::new(base_x, cy - bar_h), Pos2::new(base_x, cy + bar_h)],
                Stroke::new(w * 1.4_f32, color),
            );
            let col_x = placed
                .pins
                .first()
                .map(|pp| to_screen(pp.pos).x)
                .unwrap_or(sr.right() - 16.0_f32);
            let c_join = Pos2::new(col_x, cy - bar_h * 0.95_f32);
            let e_join = Pos2::new(col_x, cy + bar_h * 0.95_f32);
            // Collector lead.
            painter.line_segment([Pos2::new(base_x, cy - bar_h * 0.38_f32), c_join], stroke);
            painter.line_segment([c_join, Pos2::new(col_x, sr.top())], stroke);
            // Emitter lead + arrow.
            let e_start = Pos2::new(base_x, cy + bar_h * 0.38_f32);
            painter.line_segment([e_start, e_join], stroke);
            painter.line_segment([e_join, Pos2::new(col_x, sr.bottom())], stroke);
            let dir = (e_join - e_start).normalized();
            let arrow_len = (r * 0.34_f32).clamp(4.5_f32, 9.0_f32);
            if is_pnp {
                paint_arrowhead(painter, e_start + dir * (r * 0.25_f32), -dir, arrow_len, color);
            } else {
                paint_arrowhead(painter, e_join - dir * (r * 0.08_f32), dir, arrow_len, color);
            }
        }
        ComponentKind::Mosfet { is_pmos } => {
            let r = (sr.width().min(sr.height()) * 0.34_f32).max(12.0_f32);
            let gate_x = cx - r * 0.36_f32;
            let chan_x = cx - r * 0.14_f32;
            let bar_h = r * 0.66_f32;
            let drain_x = placed
                .pins
                .first()
                .map(|pp| to_screen(pp.pos).x)
                .unwrap_or(sr.right() - 16.0_f32);

            // Gate lead & insulated gate bar.
            painter.line_segment([Pos2::new(sr.left(), cy), Pos2::new(gate_x, cy)], stroke);
            painter.line_segment(
                [Pos2::new(gate_x, cy - bar_h), Pos2::new(gate_x, cy + bar_h)],
                Stroke::new(w * 1.15_f32, color),
            );
            // 3-segment broken MOSFET channel bar.
            for seg in [-1.0_f32, 0.0_f32, 1.0_f32] {
                let sy = cy + seg * bar_h * 0.68_f32;
                let half_seg = bar_h * 0.22_f32;
                painter.line_segment(
                    [Pos2::new(chan_x, sy - half_seg), Pos2::new(chan_x, sy + half_seg)],
                    Stroke::new(w * 1.35_f32, color),
                );
            }
            // Drain (top) and Source (bottom) leads.
            let d_y = cy - bar_h * 0.68_f32;
            let s_y = cy + bar_h * 0.68_f32;
            painter.line_segment([Pos2::new(chan_x, d_y), Pos2::new(drain_x, d_y)], stroke);
            painter.line_segment([Pos2::new(drain_x, d_y), Pos2::new(drain_x, sr.top())], stroke);
            painter.line_segment([Pos2::new(chan_x, s_y), Pos2::new(drain_x, s_y)], stroke);
            painter.line_segment([Pos2::new(drain_x, s_y), Pos2::new(drain_x, sr.bottom())], stroke);
            // Center body arrow (NMOS points into channel, PMOS points out of channel).
            painter.line_segment([Pos2::new(chan_x, cy), Pos2::new(drain_x, cy)], stroke);
            let arrow_len = (r * 0.30_f32).clamp(4.5_f32, 8.5_f32);
            if is_pmos {
                paint_arrowhead(
                    painter,
                    Pos2::new(drain_x - r * 0.12_f32, cy),
                    Vec2::new(1.0, 0.0),
                    arrow_len,
                    color,
                );
            } else {
                paint_arrowhead(
                    painter,
                    Pos2::new(chan_x + r * 0.08_f32, cy),
                    Vec2::new(-1.0, 0.0),
                    arrow_len,
                    color,
                );
            }
            if placed.pins.len() >= 4 {
                painter.line_segment([Pos2::new(drain_x, cy), Pos2::new(sr.right(), cy)], stroke);
            }
        }
        ComponentKind::Jfet { is_pjfet } => {
            let r = (sr.width().min(sr.height()) * 0.34_f32).max(12.0_f32);
            let chan_x = cx - r * 0.16_f32;
            let bar_h = r * 0.68_f32;
            let drain_x = placed
                .pins
                .first()
                .map(|pp| to_screen(pp.pos).x)
                .unwrap_or(sr.right() - 16.0_f32);
            painter.line_segment([Pos2::new(sr.left(), cy), Pos2::new(chan_x, cy)], stroke);
            let arr_len = (r * 0.30_f32).clamp(4.5_f32, 8.5_f32);
            if is_pjfet {
                paint_arrowhead(
                    painter,
                    Pos2::new(sr.left() + (chan_x - sr.left()) * 0.45_f32, cy),
                    Vec2::new(-1.0, 0.0),
                    arr_len,
                    color,
                );
            } else {
                paint_arrowhead(
                    painter,
                    Pos2::new(chan_x - 2.0_f32, cy),
                    Vec2::new(1.0, 0.0),
                    arr_len,
                    color,
                );
            }
            painter.line_segment(
                [Pos2::new(chan_x, cy - bar_h), Pos2::new(chan_x, cy + bar_h)],
                Stroke::new(w * 1.4_f32, color),
            );
            let d_y = cy - bar_h * 0.70_f32;
            let s_y = cy + bar_h * 0.70_f32;
            painter.line_segment([Pos2::new(chan_x, d_y), Pos2::new(drain_x, d_y)], stroke);
            painter.line_segment([Pos2::new(drain_x, d_y), Pos2::new(drain_x, sr.top())], stroke);
            painter.line_segment([Pos2::new(chan_x, s_y), Pos2::new(drain_x, s_y)], stroke);
            painter.line_segment([Pos2::new(drain_x, s_y), Pos2::new(drain_x, sr.bottom())], stroke);
        }
        ComponentKind::ControlledVoltage { .. } | ComponentKind::ControlledCurrent { .. } => {
            let rx = sr.width() * 0.24_f32;
            let ry = sr.height() * 0.32_f32;
            let diamond = vec![
                Pos2::new(cx, cy - ry),
                Pos2::new(cx + rx, cy),
                Pos2::new(cx, cy + ry),
                Pos2::new(cx - rx, cy),
            ];
            painter.add(Shape::convex_polygon(
                diamond,
                p.panel.lerp_to_gamma(p.purple, if dark { 0.18 } else { 0.10 }),
                stroke,
            ));
            for pp in &placed.pins {
                let sp = to_screen(pp.pos);
                let target = match pp.side {
                    PinSide::Left => Pos2::new(cx - rx * 0.7_f32, sp.y),
                    PinSide::Right => Pos2::new(cx + rx * 0.7_f32, sp.y),
                    PinSide::Top => Pos2::new(cx, cy - ry),
                    PinSide::Bottom => Pos2::new(cx, cy + ry),
                };
                painter.line_segment([sp, target], stroke);
            }
            if matches!(comp.kind, ComponentKind::ControlledVoltage { .. }) {
                let m = ry * 0.22_f32;
                painter.line_segment(
                    [Pos2::new(cx - m, cy - m), Pos2::new(cx + m, cy - m)],
                    Stroke::new(w * 0.9_f32, color),
                );
                painter.line_segment(
                    [Pos2::new(cx, cy - 2.0_f32 * m), Pos2::new(cx, cy)],
                    Stroke::new(w * 0.9_f32, color),
                );
                painter.line_segment(
                    [Pos2::new(cx - m, cy + m * 1.1_f32), Pos2::new(cx + m, cy + m * 1.1_f32)],
                    Stroke::new(w * 0.9_f32, color),
                );
            } else {
                let top = Pos2::new(cx, cy - ry * 0.48_f32);
                let bot = Pos2::new(cx, cy + ry * 0.48_f32);
                painter.line_segment([top, bot], Stroke::new(w * 0.95_f32, color));
                paint_arrowhead(painter, bot, Vec2::new(0.0, 1.0), ry * 0.34_f32, color);
            }
        }
        ComponentKind::Switch { .. } => {
            let left_contact = Pos2::new(cx - sr.width() * 0.16_f32, cy);
            let right_contact = Pos2::new(cx + sr.width() * 0.16_f32, cy);
            let cr = (3.5_f32 * scale_sqrt).clamp(2.4_f32, 5.0_f32);
            painter.circle_stroke(left_contact, cr, stroke);
            painter.circle_stroke(right_contact, cr, stroke);
            // Open switch lever.
            painter.line_segment(
                [
                    left_contact + Vec2::new(cr, 0.0),
                    Pos2::new(right_contact.x - cr * 0.5_f32, cy - sr.height() * 0.24_f32),
                ],
                Stroke::new(w * 1.2_f32, color),
            );
            for pp in &placed.pins {
                let sp = to_screen(pp.pos);
                let dst = if pp.side == PinSide::Left {
                    left_contact
                } else {
                    right_contact
                };
                painter.line_segment([sp, dst], Stroke::new(w * 0.85_f32, color));
            }
        }
        ComponentKind::Subcircuit => {
            // IC package header bar + pin-1 orientation notch + pin labels.
            let hdr_h = (22.0_f32 * scale).clamp(12.0_f32, 28.0_f32);
            let hdr_rect = Rect::from_min_size(sr.min, Vec2::new(sr.width(), hdr_h));
            let hdr_fill = p.panel.lerp_to_gamma(
                p.accent,
                if dimmed {
                    0.06_f32
                } else if dark {
                    0.22_f32
                } else {
                    0.15_f32
                },
            );
            painter.rect_filled(
                hdr_rect,
                CornerRadius {
                    nw: 6,
                    ne: 6,
                    sw: 0,
                    se: 0,
                },
                hdr_fill,
            );
            painter.line_segment(
                [
                    Pos2::new(sr.left(), hdr_rect.bottom()),
                    Pos2::new(sr.right(), hdr_rect.bottom()),
                ],
                Stroke::new(0.85_f32, p.border),
            );
            // IC top-center notch semicircle.
            let nr = (4.5_f32 * scale).clamp(2.5_f32, 7.0_f32);
            painter.circle_stroke(Pos2::new(cx, sr.top()), nr, Stroke::new(1.0_f32, color));

            if scale >= 0.40_f32 {
                let clip = hdr_rect.shrink(3.0_f32).intersect(painter.clip_rect());
                if clip.is_positive() {
                    let hdr_fg = p.ink_on(color, hdr_fill);
                    let g = galleys.layout_mono(
                        painter,
                        &placed.subckt_header,
                        (10.5_f32 * scale).clamp(7.0_f32, 14.0_f32),
                    );
                    painter.with_clip_rect(clip).galley(
                        Pos2::new(
                            hdr_rect.center().x - g.size().x * 0.5_f32,
                            hdr_rect.center().y - g.size().y * 0.5_f32,
                        ),
                        g,
                        hdr_fg,
                    );
                }
            }
            if scale >= 0.50_f32 {
                let pin_sz = (9.0_f32 * scale).clamp(6.5_f32, 12.0_f32);
                let pin_fg = if dimmed {
                    p.muted.gamma_multiply(0.45_f32)
                } else {
                    p.muted
                };
                let pin_label_cull = painter.clip_rect().expand(72.0_f32);
                for pp in &placed.pins {
                    let Some(pin) = comp.pins.get(pp.pin_idx) else {
                        continue;
                    };
                    let sp = to_screen(pp.pos);
                    if !pin_label_cull.contains(sp) {
                        continue;
                    }
                    let label = truncate_chars_cow(&pin.pin_label, 8);
                    let g = galleys.layout_mono(painter, &label, pin_sz);
                    let pos = match pp.side {
                        PinSide::Left => {
                            Pos2::new(sp.x + 5.0_f32, sp.y - g.size().y * 0.5_f32)
                        }
                        PinSide::Right => {
                            Pos2::new(sp.x - g.size().x - 5.0_f32, sp.y - g.size().y * 0.5_f32)
                        }
                        PinSide::Top => {
                            Pos2::new(sp.x - g.size().x * 0.5_f32, sp.y + 3.0_f32)
                        }
                        PinSide::Bottom => {
                            Pos2::new(sp.x - g.size().x * 0.5_f32, sp.y - g.size().y - 3.0_f32)
                        }
                    };
                    painter.galley(pos, g, pin_fg);
                }
            }
        }
    }
}

fn paint_gnd_symbol(
    painter: &egui::Painter,
    tip: Pos2,
    scale: f32,
    color: Color32,
    stroke_w: f32,
) {
    let s = Stroke::new(stroke_w, color);
    let w1 = (9.0_f32 * scale).clamp(5.0_f32, 16.0_f32);
    let w2 = w1 * 0.62_f32;
    let w3 = w1 * 0.28_f32;
    let dy = (3.8_f32 * scale).clamp(2.2_f32, 6.5_f32);
    painter.line_segment([Pos2::new(tip.x - w1, tip.y), Pos2::new(tip.x + w1, tip.y)], s);
    painter.line_segment(
        [Pos2::new(tip.x - w2, tip.y + dy), Pos2::new(tip.x + w2, tip.y + dy)],
        s,
    );
    painter.line_segment(
        [
            Pos2::new(tip.x - w3, tip.y + dy * 2.0_f32),
            Pos2::new(tip.x + w3, tip.y + dy * 2.0_f32),
        ],
        s,
    );
}

#[allow(clippy::too_many_arguments)]
fn paint_supply_symbol(
    painter: &egui::Painter,
    galleys: &mut SpiceGalleyCache,
    tip: Pos2,
    name: &str,
    scale: f32,
    scale_sqrt: f32,
    color: Color32,
    p: theme::Palette,
    dark: bool,
) {
    let w = (8.0_f32 * scale).clamp(4.5_f32, 14.0_f32);
    painter.line_segment(
        [Pos2::new(tip.x - w, tip.y), Pos2::new(tip.x + w, tip.y)],
        Stroke::new((2.0_f32 * scale_sqrt).clamp(1.4_f32, 3.0_f32), color),
    );
    if scale >= 0.45_f32 {
        paint_net_pill(
            painter,
            galleys,
            Pos2::new(tip.x, tip.y - (10.0_f32 * scale).clamp(7.0_f32, 14.0_f32)),
            name,
            color,
            p,
            dark,
            scale_sqrt,
            false,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_net_pill(
    painter: &egui::Painter,
    galleys: &mut SpiceGalleyCache,
    center: Pos2,
    text: &str,
    color: Color32,
    p: theme::Palette,
    dark: bool,
    scale_sqrt: f32,
    emphasized: bool,
) {
    let font_sz = (9.5_f32 * scale_sqrt).clamp(7.5_f32, 12.5_f32);
    let label = truncate_chars_cow(text, 18);
    let galley = galleys.layout_mono(painter, &label, font_sz);
    let pad = Vec2::new(8.0_f32, 3.0_f32);
    let pill = Rect::from_center_size(center, galley.size() + pad);
    if !pill.intersects(painter.clip_rect()) {
        return;
    }
    let bg = if emphasized {
        p.panel.lerp_to_gamma(color, if dark { 0.30 } else { 0.20 })
    } else {
        floating_glass_bg(p, dark)
    };
    let fg = p.ink_on(color, bg);
    painter.rect_filled(pill, 4, bg);
    painter.rect_stroke(
        pill,
        4,
        Stroke::new(if emphasized { 1.1_f32 } else { 0.7_f32 }, color.gamma_multiply(0.65_f32)),
        StrokeKind::Inside,
    );
    painter.galley(
        Pos2::new(
            pill.left() + pad.x * 0.5_f32,
            pill.center().y - galley.size().y * 0.5_f32,
        ),
        galley,
        fg,
    );
}

// ============================================================================
// Hit Testing & Geometry Utilities
// ============================================================================

fn extend_bounds(bounds: &mut Option<Rect>, pt: Pos2) {
    if let Some(r) = bounds {
        r.min.x = r.min.x.min(pt.x);
        r.min.y = r.min.y.min(pt.y);
        r.max.x = r.max.x.max(pt.x);
        r.max.y = r.max.y.max(pt.y);
    } else {
        *bounds = Some(Rect::from_min_max(pt, pt));
    }
}

fn inductor_horiz_arc_unit() -> &'static [(f32, f32); 9] {
    static TABLE: OnceLock<[(f32, f32); 9]> = OnceLock::new();
    TABLE.get_or_init(|| {
        std::array::from_fn(|step| {
            let ang = PI - (step as f32 / 8.0_f32) * PI;
            (ang.cos(), ang.sin())
        })
    })
}

fn inductor_vert_arc_unit() -> &'static [(f32, f32); 9] {
    static TABLE: OnceLock<[(f32, f32); 9]> = OnceLock::new();
    TABLE.get_or_init(|| {
        std::array::from_fn(|step| {
            let ang = -PI * 0.5_f32 + (step as f32 / 8.0_f32) * PI;
            (ang.cos(), ang.sin())
        })
    })
}

fn sine_source_unit() -> &'static [(f32, f32); 17] {
    static TABLE: OnceLock<[(f32, f32); 17]> = OnceLock::new();
    TABLE.get_or_init(|| {
        std::array::from_fn(|i| {
            let frac = i as f32 / 16.0_f32;
            let t = frac * 2.0_f32 * PI;
            (-0.55_f32 + frac * 1.1_f32, t.sin() * 0.34_f32)
        })
    })
}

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

fn dist_sq_point_to_segment(p: Pos2, a: Pos2, b: Pos2) -> f32 {
    let ab = b - a;
    let len_sq = ab.length_sq();
    if len_sq < 1e-6_f32 {
        return p.distance_sq(a);
    }
    let t = ((p - a).dot(ab) / len_sq).clamp(0.0_f32, 1.0_f32);
    let proj = a + ab * t;
    p.distance_sq(proj)
}

fn dist_point_to_segment(p: Pos2, a: Pos2, b: Pos2) -> f32 {
    dist_sq_point_to_segment(p, a, b).sqrt()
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

fn paint_arrowhead(
    painter: &egui::Painter,
    tip: Pos2,
    dir: Vec2,
    len: f32,
    color: Color32,
) {
    if dir.length_sq() < 1e-6_f32 {
        return;
    }
    let u = dir.normalized();
    let perp = Vec2::new(-u.y, u.x);
    let base = tip - u * len;
    let wing = perp * (len * 0.42_f32);
    painter.add(Shape::convex_polygon(
        vec![tip, base + wing, base - wing],
        color,
        Stroke::NONE,
    ));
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

fn floating_glass_bg(p: theme::Palette, dark: bool) -> Color32 {
    if dark {
        Color32::from_rgba_unmultiplied(p.panel.r(), p.panel.g(), p.panel.b(), 238)
    } else {
        Color32::from_rgba_unmultiplied(p.panel.r(), p.panel.g(), p.panel.b(), 244)
    }
}

fn looks_anonymous_net(name: &str) -> bool {
    let bytes = name.as_bytes();
    if bytes.len() >= 3
        && bytes[0].eq_ignore_ascii_case(&b'N')
        && bytes[1..].iter().all(|b| b.is_ascii_digit())
    {
        return true;
    }
    if bytes.len() >= 5 && bytes[..3].eq_ignore_ascii_case(b"NET") {
        return true;
    }
    false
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
                egui::Label::new(
                    RichText::new(text)
                        .monospace()
                        .size(11.0_f32)
                        .color(ink),
                )
                .wrap_mode(egui::TextWrapMode::Extend)
                .selectable(false),
            )
        })
        .response
}

fn truncate_chars_cow(text: &str, max_chars: usize) -> Cow<'_, str> {
    let mut indices = text.char_indices();
    if indices.nth(max_chars).is_none() {
        return Cow::Borrowed(text);
    }
    let keep = max_chars.saturating_sub(1);
    let end = text
        .char_indices()
        .nth(keep)
        .map(|(idx, _)| idx)
        .unwrap_or(text.len());
    let mut out = String::with_capacity(end + '…'.len_utf8());
    out.push_str(&text[..end]);
    out.push('…');
    Cow::Owned(out)
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    truncate_chars_cow(text, max_chars).into_owned()
}
