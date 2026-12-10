use eframe::egui::{Pos2, Rect, Vec2};

// ---------------------------------------------------------------------------
// Diagram IR (Graph / Flowchart & Sequence)
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum DiagramFlavor {
    DotDigraph,
    DotGraph,
    MermaidFlowchart,
    MermaidSequence,
    MermaidState,
    MermaidClass,
    MermaidEr,
    MermaidPie,
    MermaidGantt,
    MermaidTimeline,
    MermaidMindmap,
    MermaidGitGraph,
}

impl DiagramFlavor {
    pub(super) fn chip_label(self) -> &'static str {
        match self {
            Self::DotDigraph => "Graphviz Digraph",
            Self::DotGraph => "Graphviz Graph",
            Self::MermaidFlowchart => "Mermaid Flowchart",
            Self::MermaidSequence => "Mermaid Sequence",
            Self::MermaidState => "Mermaid State",
            Self::MermaidClass => "Mermaid Class",
            Self::MermaidEr => "Mermaid ER",
            Self::MermaidPie => "Mermaid Pie",
            Self::MermaidGantt => "Mermaid Gantt",
            Self::MermaidTimeline => "Mermaid Timeline",
            Self::MermaidMindmap => "Mermaid Mindmap",
            Self::MermaidGitGraph => "Mermaid GitGraph",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum NodeShape {
    Box,
    #[default]
    Rounded,
    Diamond,
    Circle,
    Stadium,
}

impl NodeShape {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Box => "Box",
            Self::Rounded => "Rounded",
            Self::Diamond => "Decision",
            Self::Circle => "Circle",
            Self::Stadium => "Stadium",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum EdgeStyle {
    #[default]
    Solid,
    Dashed,
    Thick,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum LayoutDir {
    #[default]
    TB,
    BT,
    LR,
    RL,
}

impl LayoutDir {
    pub(super) fn is_horizontal(self) -> bool {
        matches!(self, Self::LR | Self::RL)
    }

    pub(super) fn is_reversed(self) -> bool {
        matches!(self, Self::BT | Self::RL)
    }
}

#[derive(Clone, Debug)]
pub(super) struct GraphNode {
    pub(super) id: String,
    pub(super) label: String,
    pub(super) shape: NodeShape,
    pub(super) cluster: Option<usize>,
    pub(super) detail: Option<String>,
}

#[derive(Clone, Debug)]
pub(super) struct GraphEdge {
    pub(super) from: usize,
    pub(super) to: usize,
    pub(super) label: Option<String>,
    pub(super) style: EdgeStyle,
    pub(super) directed: bool,
    pub(super) bidirectional: bool,
}

#[derive(Clone, Debug)]
pub(super) struct ClusterGroup {
    pub(super) label: String,
    pub(super) members: Vec<usize>,
}

#[derive(Clone, Debug)]
pub(super) struct GraphModel {
    pub(super) title: Option<String>,
    pub(super) default_dir: LayoutDir,
    pub(super) nodes: Vec<GraphNode>,
    pub(super) edges: Vec<GraphEdge>,
    pub(super) clusters: Vec<ClusterGroup>,
}

#[derive(Clone, Debug)]
pub(super) struct SeqParticipant {
    pub(super) id: String,
    pub(super) label: String,
    pub(super) is_actor: bool,
}

#[derive(Clone, Debug)]
pub(super) struct SeqMessage {
    pub(super) from: usize,
    pub(super) to: usize,
    pub(super) label: String,
    pub(super) dashed: bool,
    pub(super) async_arrow: bool,
    pub(super) cross_end: bool,
    pub(super) bidirectional: bool,
}

#[derive(Clone, Debug)]
pub(super) struct SeqBand {
    pub(super) kind: String,
    pub(super) label: String,
    pub(super) start_row: usize,
    pub(super) end_row: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SeqNotePlacement {
    Over,
    LeftOf,
    RightOf,
}

#[derive(Clone, Debug)]
pub(super) struct SeqNote {
    pub(super) row: usize,
    pub(super) from: usize,
    pub(super) to: usize,
    pub(super) placement: SeqNotePlacement,
    pub(super) text: String,
}

#[derive(Clone, Debug)]
pub(super) struct SequenceModel {
    pub(super) title: Option<String>,
    pub(super) autonumber: bool,
    pub(super) participants: Vec<SeqParticipant>,
    pub(super) messages: Vec<SeqMessage>,
    pub(super) bands: Vec<SeqBand>,
    pub(super) notes: Vec<SeqNote>,
}

#[derive(Clone, Debug)]
pub(super) struct PieSlice {
    pub(super) label: String,
    pub(super) value: f64,
}

#[derive(Clone, Debug)]
pub(super) struct PieModel {
    pub(super) title: Option<String>,
    pub(super) show_data: bool,
    pub(super) slices: Vec<PieSlice>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum TaskStatus {
    Normal,
    Active,
    Done,
    Crit,
    Milestone,
}

impl TaskStatus {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Normal => "Scheduled",
            Self::Active => "Active",
            Self::Done => "Done",
            Self::Crit => "Critical",
            Self::Milestone => "Milestone",
        }
    }
}

#[derive(Clone, Debug)]
pub(super) struct TimelineItem {
    pub(super) section_idx: usize,
    pub(super) label: String,
    pub(super) detail: Option<String>,
    pub(super) start: f32,
    pub(super) duration: f32,
    pub(super) status: TaskStatus,
    pub(super) range_text: String,
}

#[derive(Clone, Debug)]
pub(super) struct TimelineModel {
    pub(super) title: Option<String>,
    pub(super) is_gantt: bool,
    pub(super) sections: Vec<String>,
    pub(super) items: Vec<TimelineItem>,
    pub(super) axis_ticks: Vec<(f32, String)>,
    pub(super) span: f32,
}

pub(super) enum DiagramModel {
    Graph(GraphModel),
    Sequence(SequenceModel),
    Pie(PieModel),
    Timeline(TimelineModel),
}

impl DiagramModel {
    pub(super) fn title(&self) -> Option<&str> {
        match self {
            Self::Graph(g) => g.title.as_deref(),
            Self::Sequence(s) => s.title.as_deref(),
            Self::Pie(p) => p.title.as_deref(),
            Self::Timeline(t) => t.title.as_deref(),
        }
        .map(str::trim)
        .filter(|s| !s.is_empty())
    }
}

// ---------------------------------------------------------------------------
// Layout geometry
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub(super) struct PlacedNode {
    pub(super) rect: Rect,
    pub(super) lines: Vec<String>,
}

#[derive(Clone, Debug)]
pub(super) struct PlacedCluster {
    pub(super) cluster_idx: usize,
    pub(super) rect: Rect,
}

#[derive(Clone, Debug)]
pub(super) struct PlacedEdge {
    pub(super) edge_idx: usize,
    pub(super) points: Vec<Pos2>,
    pub(super) label_pos: Pos2,
    pub(super) arrow_tip: Pos2,
    pub(super) arrow_dir: Vec2,
    pub(super) start_tip: Pos2,
    pub(super) start_dir: Vec2,
}

#[derive(Clone, Debug)]
pub(super) struct GraphLayout {
    pub(super) nodes: Vec<PlacedNode>,
    pub(super) clusters: Vec<PlacedCluster>,
    pub(super) edges: Vec<PlacedEdge>,
    pub(super) bounds: Rect,
}

#[derive(Clone, Debug)]
pub(super) struct SeqLayout {
    pub(super) participant_x: Vec<f32>,
    pub(super) header_rects: Vec<Rect>,
    pub(super) footer_rects: Vec<Rect>,
    pub(super) lifeline_top: f32,
    pub(super) lifeline_bottom: f32,
    pub(super) row_y: Vec<f32>,
    pub(super) band_rects: Vec<Rect>,
    pub(super) note_rects: Vec<Rect>,
    pub(super) bounds: Rect,
}

#[derive(Clone, Debug)]
pub(super) struct PieLayout {
    pub(super) center: Pos2,
    pub(super) radius: f32,
    pub(super) slice_angles: Vec<(f32, f32)>,
    pub(super) legend_rects: Vec<Rect>,
    pub(super) bounds: Rect,
}

#[derive(Clone, Debug)]
pub(super) struct TimelineSectionBand {
    pub(super) section_idx: usize,
    pub(super) rect: Rect,
}

#[derive(Clone, Debug)]
pub(super) struct TimelineLayout {
    pub(super) axis_y: f32,
    pub(super) track_left: f32,
    pub(super) track_right: f32,
    pub(super) section_bands: Vec<TimelineSectionBand>,
    pub(super) item_rects: Vec<Rect>,
    pub(super) row_rects: Vec<Rect>,
    pub(super) tick_x: Vec<(f32, String)>,
    pub(super) bounds: Rect,
}
