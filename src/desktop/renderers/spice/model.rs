//! SPICE circuit intermediate representation (IR), layout geometry types, and
//! shared canonicalization/text helpers.

use eframe::egui::{Pos2, Rect};
use std::borrow::Cow;

// ============================================================================
// SPICE IR
// ============================================================================

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SourceWaveform {
    Dc,
    Sin,
    Pulse,
    Ac,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ComponentKind {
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
    pub(super) fn display_type(self) -> &'static str {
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

    pub(super) fn is_independent_source(self) -> bool {
        matches!(self, Self::VoltageSource(_) | Self::CurrentSource(_))
    }

    pub(super) fn is_passive_two_pin(self) -> bool {
        matches!(
            self,
            Self::Resistor | Self::Capacitor | Self::Inductor | Self::Diode
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum NetKind {
    Ground,
    Supply,
    InputRail,
    OutputRail,
    Signal,
}

impl NetKind {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Ground => "Ground Rail",
            Self::Supply => "Supply Rail",
            Self::InputRail => "Input Rail",
            Self::OutputRail => "Output Rail",
            Self::Signal => "Signal Net",
        }
    }

    pub(super) fn is_bus_rail(self) -> bool {
        matches!(self, Self::Ground | Self::Supply)
    }
}

#[derive(Clone, Debug)]
pub(super) struct PinConnection {
    pub(super) pin_label: String,
    pub(super) net_idx: usize,
}

#[derive(Clone, Debug)]
pub(super) struct SpiceComponent {
    pub(super) refdes: String,
    pub(super) kind: ComponentKind,
    pub(super) pins: Vec<PinConnection>,
    pub(super) value: String,
    pub(super) model_ref: Option<String>,
    pub(super) extra_params: Vec<String>,
    pub(super) raw_line: String,
}

#[derive(Clone, Debug)]
pub(super) struct SpiceCoupling {
    pub(super) refdes: String,
    pub(super) inductors: Vec<String>,
    pub(super) comp_indices: Vec<usize>,
    pub(super) k_value: String,
    pub(super) badge_label: String,
    pub(super) raw_line: String,
}

#[derive(Clone, Debug)]
pub(super) struct SpiceNet {
    pub(super) key: String,
    pub(super) name: String,
    pub(super) rail_label: String,
    pub(super) kind: NetKind,
    pub(super) pins: Vec<(usize, usize)>,
}

#[derive(Clone, Debug)]
pub(super) struct SpiceModel {
    pub(super) name: String,
    pub(super) kind: String,
    pub(super) params: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SimKind {
    Tran,
    Ac,
    Dc,
    Op,
    Meas,
}

impl SimKind {
    pub(super) fn badge(self) -> &'static str {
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
pub(super) struct SimDirective {
    pub(super) kind: SimKind,
    pub(super) raw_line: String,
}

#[derive(Clone, Debug)]
pub(super) struct SpiceParam {
    pub(super) name: String,
    pub(super) value: String,
}

#[derive(Clone, Debug)]
pub(super) struct SpiceScope {
    pub(super) name: String,
    pub(super) ports: Vec<String>,
    pub(super) components: Vec<SpiceComponent>,
    pub(super) couplings: Vec<SpiceCoupling>,
    pub(super) nets: Vec<SpiceNet>,
    pub(super) sorted_net_indices: Vec<usize>,
    pub(super) layout: CircuitLayout,
}

#[derive(Clone, Debug)]
pub(super) struct SpiceNetlist {
    pub(super) title: String,
    pub(super) scopes: Vec<SpiceScope>,
    pub(super) active_scope: usize,
    pub(super) models: Vec<SpiceModel>,
    pub(super) sim_directives: Vec<SimDirective>,
    pub(super) params: Vec<SpiceParam>,
}

// ============================================================================
// Layout Geometry
// ============================================================================

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum CompOrientation {
    Horizontal,
    Vertical,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PinSide {
    Left,
    Right,
    Top,
    Bottom,
}

#[derive(Clone, Debug)]
pub(super) struct PlacedPin {
    pub(super) pin_idx: usize,
    pub(super) net_idx: usize,
    pub(super) pos: Pos2,
    pub(super) side: PinSide,
}

#[derive(Clone, Debug)]
pub(super) struct PlacedComponent {
    pub(super) comp_idx: usize,
    pub(super) rect: Rect,
    pub(super) orientation: CompOrientation,
    pub(super) pins: Vec<PlacedPin>,
    pub(super) subckt_header: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum RailStubKind {
    GroundSymbol,
    SupplyTag,
}

#[derive(Clone, Debug)]
pub(super) struct RailStub {
    pub(super) pin_pos: Pos2,
    pub(super) end_pos: Pos2,
    pub(super) kind: RailStubKind,
}

#[derive(Clone, Debug)]
pub(super) struct RoutedNet {
    pub(super) net_idx: usize,
    pub(super) segments: Vec<[Pos2; 2]>,
    pub(super) junctions: Vec<Pos2>,
    pub(super) stubs: Vec<RailStub>,
    pub(super) rail_bar: Option<[Pos2; 2]>,
    pub(super) label_pos: Option<Pos2>,
    pub(super) bounds: Option<Rect>,
}

#[derive(Clone, Debug)]
pub(super) struct PlacedCoupling {
    pub(super) coupling_idx: usize,
    pub(super) from_pos: Pos2,
    pub(super) to_pos: Pos2,
    pub(super) control_pos: Pos2,
    pub(super) badge_pos: Pos2,
    pub(super) dot_positions: Vec<Pos2>,
    pub(super) bounds: Rect,
}

#[derive(Clone, Debug)]
pub(super) struct CircuitLayout {
    pub(super) components: Vec<PlacedComponent>,
    pub(super) nets: Vec<RoutedNet>,
    pub(super) couplings: Vec<PlacedCoupling>,
    pub(super) bounds: Rect,
}

// ============================================================================
// Shared Net & Text Helpers
// ============================================================================

pub(super) fn normalize_net_key(name: &str) -> String {
    let up = name.trim().to_ascii_uppercase();
    if up == "GND" || up == "0V" || up == "0" {
        "0".to_owned()
    } else {
        up
    }
}

pub(super) fn looks_anonymous_net(name: &str) -> bool {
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

pub(super) fn truncate_chars_cow(text: &str, max_chars: usize) -> Cow<'_, str> {
    crate::desktop::fmt::truncate_chars_cow(text, max_chars)
}

pub(super) fn truncate_chars(text: &str, max_chars: usize) -> String {
    crate::desktop::fmt::truncate_chars(text, max_chars)
}
