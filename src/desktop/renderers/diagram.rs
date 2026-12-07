//! Pure-Rust interactive Graphviz DOT & Mermaid diagram parser, layout engine, and canvas.

use super::{
    FileProbe, FileRenderer, MetadataChip, RenderInput, RenderProfile, RenderedView,
    RendererDescriptor, RendererGroup, RendererRegistry, ShellAction, ViewCapabilities,
    ViewCommand,
};
use crate::desktop::{design, theme};
use eframe::egui::{
    self, Color32, CornerRadius, CursorIcon, FontId, Pos2, Rect, RichText, Sense, Shape, Stroke,
    StrokeKind, Ui, UiBuilder, Vec2,
};
use std::{
    collections::{BTreeMap, HashMap},
    sync::Arc,
};

const MAX_DIAGRAM_BYTES: u64 = 4 * 1024 * 1024;
const MIN_ZOOM: f32 = 0.15;
const MAX_ZOOM: f32 = 4.0;

// ---------------------------------------------------------------------------
// Diagram IR (Graph / Flowchart & Sequence)
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DiagramFlavor {
    DotDigraph,
    DotGraph,
    MermaidFlowchart,
    MermaidSequence,
    MermaidState,
    MermaidClass,
    MermaidEr,
}

impl DiagramFlavor {
    fn chip_label(self) -> &'static str {
        match self {
            Self::DotDigraph => "Graphviz Digraph",
            Self::DotGraph => "Graphviz Graph",
            Self::MermaidFlowchart => "Mermaid Flowchart",
            Self::MermaidSequence => "Mermaid Sequence",
            Self::MermaidState => "Mermaid State",
            Self::MermaidClass => "Mermaid Class",
            Self::MermaidEr => "Mermaid ER",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum NodeShape {
    Box,
    #[default]
    Rounded,
    Diamond,
    Circle,
    Stadium,
}

impl NodeShape {
    fn label(self) -> &'static str {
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
enum EdgeStyle {
    #[default]
    Solid,
    Dashed,
    Thick,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum LayoutDir {
    #[default]
    TB,
    LR,
}

#[derive(Clone, Debug)]
struct GraphNode {
    id: String,
    label: String,
    shape: NodeShape,
    cluster: Option<usize>,
    detail: Option<String>,
}

#[derive(Clone, Debug)]
struct GraphEdge {
    from: usize,
    to: usize,
    label: Option<String>,
    style: EdgeStyle,
    directed: bool,
    bidirectional: bool,
}

#[derive(Clone, Debug)]
struct ClusterGroup {
    label: String,
    members: Vec<usize>,
}

#[derive(Clone, Debug)]
struct GraphModel {
    title: Option<String>,
    default_dir: LayoutDir,
    nodes: Vec<GraphNode>,
    edges: Vec<GraphEdge>,
    clusters: Vec<ClusterGroup>,
}

#[derive(Clone, Debug)]
struct SeqParticipant {
    id: String,
    label: String,
    is_actor: bool,
}

#[derive(Clone, Debug)]
struct SeqMessage {
    from: usize,
    to: usize,
    label: String,
    dashed: bool,
    async_arrow: bool,
    cross_end: bool,
}

#[derive(Clone, Debug)]
struct SeqBand {
    kind: String,
    label: String,
    start_row: usize,
    end_row: usize,
}

#[derive(Clone, Debug)]
struct SeqNote {
    row: usize,
    from: usize,
    to: usize,
    text: String,
}

#[derive(Clone, Debug)]
struct SequenceModel {
    title: Option<String>,
    autonumber: bool,
    participants: Vec<SeqParticipant>,
    messages: Vec<SeqMessage>,
    bands: Vec<SeqBand>,
    notes: Vec<SeqNote>,
}

enum DiagramModel {
    Graph(GraphModel),
    Sequence(SequenceModel),
}

// ---------------------------------------------------------------------------
// Layout geometry
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
struct PlacedNode {
    rect: Rect,
    lines: Vec<String>,
}

#[derive(Clone, Debug)]
struct PlacedCluster {
    cluster_idx: usize,
    rect: Rect,
}

#[derive(Clone, Debug)]
struct PlacedEdge {
    edge_idx: usize,
    points: Vec<Pos2>,
    label_pos: Pos2,
    arrow_tip: Pos2,
    arrow_dir: Vec2,
    start_tip: Pos2,
    start_dir: Vec2,
}

#[derive(Clone, Debug)]
struct GraphLayout {
    nodes: Vec<PlacedNode>,
    clusters: Vec<PlacedCluster>,
    edges: Vec<PlacedEdge>,
    bounds: Rect,
}

#[derive(Clone, Debug)]
struct SeqLayout {
    participant_x: Vec<f32>,
    header_rects: Vec<Rect>,
    footer_rects: Vec<Rect>,
    lifeline_top: f32,
    lifeline_bottom: f32,
    row_y: Vec<f32>,
    bounds: Rect,
}

// ---------------------------------------------------------------------------
// Auto-detection & Entry Parsing
// ---------------------------------------------------------------------------

fn parse_diagram(source: &str, ext: &str) -> Result<(DiagramFlavor, DiagramModel), String> {
    let ext_lower = ext.to_ascii_lowercase();
    let sniff = sniff_diagram_flavor(source);

    let prefer_dot = match ext_lower.as_str() {
        "dot" | "gv" => true,
        "mmd" | "mermaid" => false,
        _ => matches!(sniff, Some(DiagramFlavor::DotDigraph | DiagramFlavor::DotGraph)),
    };

    if prefer_dot {
        if let Ok(parsed) = parse_dot(source) {
            return Ok(parsed);
        }
        if let Ok(parsed) = parse_mermaid(source) {
            return Ok(parsed);
        }
    } else {
        if let Ok(parsed) = parse_mermaid(source) {
            return Ok(parsed);
        }
        if let Ok(parsed) = parse_dot(source) {
            return Ok(parsed);
        }
    }
    Err("Could not parse Graphviz DOT or Mermaid diagram syntax.".into())
}

fn sniff_diagram_flavor(source: &str) -> Option<DiagramFlavor> {
    let cleaned = strip_frontmatter_only(source).0;
    for line in cleaned.lines() {
        let t = line.trim();
        if t.is_empty()
            || t.starts_with("%%")
            || t.starts_with("//")
            || t.starts_with('#')
            || t.starts_with("/*")
        {
            continue;
        }
        let lower = t.to_ascii_lowercase();
        if lower.starts_with("sequencediagram") {
            return Some(DiagramFlavor::MermaidSequence);
        }
        if lower.starts_with("flowchart") || lower.starts_with("graph ") {
            if lower.contains('{') {
                return Some(DiagramFlavor::DotGraph);
            }
            return Some(DiagramFlavor::MermaidFlowchart);
        }
        if lower.starts_with("statediagram") {
            return Some(DiagramFlavor::MermaidState);
        }
        if lower.starts_with("classdiagram") {
            return Some(DiagramFlavor::MermaidClass);
        }
        if lower.starts_with("erdiagram") {
            return Some(DiagramFlavor::MermaidEr);
        }
        if lower.starts_with("strict digraph") || lower.starts_with("digraph") {
            return Some(DiagramFlavor::DotDigraph);
        }
        if lower.starts_with("strict graph") || lower.starts_with("graph") {
            return Some(DiagramFlavor::DotGraph);
        }
        break;
    }
    None
}

// ---------------------------------------------------------------------------
// Graph Builder Helper
// ---------------------------------------------------------------------------

struct GraphBuilder {
    title: Option<String>,
    default_dir: LayoutDir,
    nodes: Vec<GraphNode>,
    index: HashMap<String, usize>,
    edges: Vec<GraphEdge>,
    clusters: Vec<ClusterGroup>,
}

impl GraphBuilder {
    fn new() -> Self {
        Self {
            title: None,
            default_dir: LayoutDir::TB,
            nodes: Vec::new(),
            index: HashMap::new(),
            edges: Vec::new(),
            clusters: Vec::new(),
        }
    }

    fn ensure_node(
        &mut self,
        id: &str,
        label: Option<String>,
        shape: Option<NodeShape>,
        cluster: Option<usize>,
    ) -> usize {
        let key = id.trim();
        if let Some(&idx) = self.index.get(key) {
            let node = &mut self.nodes[idx];
            if let Some(lbl) = label {
                if !lbl.is_empty() {
                    node.label = lbl;
                }
            }
            if let Some(sh) = shape {
                node.shape = sh;
            }
            if node.cluster.is_none() {
                if let Some(cid) = cluster {
                    node.cluster = Some(cid);
                    if !self.clusters[cid].members.contains(&idx) {
                        self.clusters[cid].members.push(idx);
                    }
                }
            }
            return idx;
        }
        let idx = self.nodes.len();
        let final_label = label
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| key.to_owned());
        self.nodes.push(GraphNode {
            id: key.to_owned(),
            label: final_label,
            shape: shape.unwrap_or(NodeShape::Rounded),
            cluster,
            detail: None,
        });
        self.index.insert(key.to_owned(), idx);
        if let Some(cid) = cluster {
            if !self.clusters[cid].members.contains(&idx) {
                self.clusters[cid].members.push(idx);
            }
        }
        idx
    }

    fn add_cluster(&mut self, label: String) -> usize {
        let idx = self.clusters.len();
        self.clusters.push(ClusterGroup {
            label,
            members: Vec::new(),
        });
        idx
    }

    fn add_edge(
        &mut self,
        from: usize,
        to: usize,
        label: Option<String>,
        style: EdgeStyle,
        directed: bool,
        bidirectional: bool,
    ) {
        self.edges.push(GraphEdge {
            from,
            to,
            label: label.filter(|s| !s.trim().is_empty()),
            style,
            directed,
            bidirectional,
        });
    }

    fn finish(mut self) -> Result<GraphModel, String> {
        if self.nodes.is_empty() {
            return Err("Diagram contains no nodes.".into());
        }
        // Drop empty clusters.
        let mut remap: HashMap<usize, usize> = HashMap::new();
        let mut kept = Vec::new();
        for (old_idx, c) in self.clusters.into_iter().enumerate() {
            if !c.members.is_empty() {
                let new_idx = kept.len();
                remap.insert(old_idx, new_idx);
                kept.push(c);
            }
        }
        for node in &mut self.nodes {
            node.cluster = node.cluster.and_then(|old| remap.get(&old).copied());
        }
        Ok(GraphModel {
            title: self.title,
            default_dir: self.default_dir,
            nodes: self.nodes,
            edges: self.edges,
            clusters: kept,
        })
    }
}

// ---------------------------------------------------------------------------
// Graphviz DOT Parser
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq)]
enum DotTok {
    Ident(String),
    Str(String),
    LBrace,
    RBrace,
    LBracket,
    RBracket,
    Semi,
    Comma,
    Eq,
    Arrow,
    DashDash,
}

fn tokenize_dot(src: &str) -> Vec<DotTok> {
    let bytes = src.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;
    let mut out = Vec::new();

    while i < len {
        let b = bytes[i];
        // Whitespace
        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        // Line comment // or #
        if (b == b'/' && i + 1 < len && bytes[i + 1] == b'/') || b == b'#' {
            while i < len && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        // Block comment /* ... */
        if b == b'/' && i + 1 < len && bytes[i + 1] == b'*' {
            i += 2;
            while i + 1 < len && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                i += 1;
            }
            i = (i + 2).min(len);
            continue;
        }
        // Quoted string "..."
        if b == b'"' {
            i += 1;
            let mut buf = String::new();
            while i < len {
                let ch = src[i..].chars().next().unwrap();
                i += ch.len_utf8();
                if ch == '"' {
                    break;
                }
                if ch == '\\' && i < len {
                    let esc = src[i..].chars().next().unwrap();
                    i += esc.len_utf8();
                    match esc {
                        'n' | 'l' | 'r' => buf.push('\n'),
                        't' => buf.push(' '),
                        '"' => buf.push('"'),
                        '\\' => buf.push('\\'),
                        other => buf.push(other),
                    }
                } else {
                    buf.push(ch);
                }
            }
            out.push(DotTok::Str(buf));
            continue;
        }
        // HTML-like label <...>
        if b == b'<' {
            i += 1;
            let mut depth = 1i32;
            let start = i;
            while i < len && depth > 0 {
                if bytes[i] == b'<' {
                    depth += 1;
                } else if bytes[i] == b'>' {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                }
                i += 1;
            }
            let raw = &src[start..i];
            if i < len && bytes[i] == b'>' {
                i += 1;
            }
            out.push(DotTok::Str(strip_simple_html_tags(raw)));
            continue;
        }
        // Operators & punctuation
        match b {
            b'{' => {
                out.push(DotTok::LBrace);
                i += 1;
                continue;
            }
            b'}' => {
                out.push(DotTok::RBrace);
                i += 1;
                continue;
            }
            b'[' => {
                out.push(DotTok::LBracket);
                i += 1;
                continue;
            }
            b']' => {
                out.push(DotTok::RBracket);
                i += 1;
                continue;
            }
            b';' => {
                out.push(DotTok::Semi);
                i += 1;
                continue;
            }
            b',' => {
                out.push(DotTok::Comma);
                i += 1;
                continue;
            }
            b'=' => {
                out.push(DotTok::Eq);
                i += 1;
                continue;
            }
            b'-' if i + 1 < len && bytes[i + 1] == b'>' => {
                out.push(DotTok::Arrow);
                i += 2;
                continue;
            }
            b'-' if i + 1 < len && bytes[i + 1] == b'-' => {
                out.push(DotTok::DashDash);
                i += 2;
                continue;
            }
            _ => {}
        }
        // Bare identifier / number / port-qualified token (a:port)
        let start = i;
        while i < len {
            let c = bytes[i];
            if c.is_ascii_whitespace()
                || matches!(c, b'{' | b'}' | b'[' | b']' | b';' | b',' | b'=' | b'"')
            {
                break;
            }
            if c == b'-' && i + 1 < len && matches!(bytes[i + 1], b'>' | b'-') {
                break;
            }
            if c == b'/' && i + 1 < len && matches!(bytes[i + 1], b'/' | b'*') {
                break;
            }
            i += 1;
        }
        if i > start {
            out.push(DotTok::Ident(src[start..i].to_owned()));
        } else {
            i += 1;
        }
    }
    out
}

fn strip_simple_html_tags(raw: &str) -> String {
    let mut out = String::new();
    let mut in_tag = false;
    let mut tag_buf = String::new();
    for ch in raw.chars() {
        if ch == '<' {
            in_tag = true;
            tag_buf.clear();
        } else if ch == '>' && in_tag {
            in_tag = false;
            let low = tag_buf.trim().to_ascii_lowercase();
            if low.starts_with("br") || low == "/tr" || low == "/p" {
                out.push('\n');
            }
        } else if in_tag {
            tag_buf.push(ch);
        } else {
            out.push(ch);
        }
    }
    out.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .trim()
        .to_owned()
}

fn parse_dot(src: &str) -> Result<(DiagramFlavor, DiagramModel), String> {
    let tokens = tokenize_dot(src);
    if tokens.is_empty() {
        return Err("Empty DOT input.".into());
    }
    let mut pos = 0usize;
    if matches!(tokens.get(pos), Some(DotTok::Ident(s)) if s.eq_ignore_ascii_case("strict")) {
        pos += 1;
    }
    let directed = match tokens.get(pos) {
        Some(DotTok::Ident(s)) if s.eq_ignore_ascii_case("digraph") => {
            pos += 1;
            true
        }
        Some(DotTok::Ident(s)) if s.eq_ignore_ascii_case("graph") => {
            pos += 1;
            false
        }
        _ => return Err("Expected DOT `digraph` or `graph` header.".into()),
    };
    let mut builder = GraphBuilder::new();
    match tokens.get(pos) {
        Some(DotTok::Ident(name)) | Some(DotTok::Str(name)) => {
            if !name.is_empty() {
                builder.title = Some(name.clone());
            }
            pos += 1;
        }
        _ => {}
    }
    if tokens.get(pos) != Some(&DotTok::LBrace) {
        return Err("Expected `{` after DOT graph header.".into());
    }
    pos += 1;
    parse_dot_block(&tokens, &mut pos, &mut builder, directed, None);

    let model = builder.finish()?;
    let flavor = if directed {
        DiagramFlavor::DotDigraph
    } else {
        DiagramFlavor::DotGraph
    };
    Ok((flavor, DiagramModel::Graph(model)))
}

fn parse_dot_attrs(tokens: &[DotTok], pos: &mut usize) -> BTreeMap<String, String> {
    let mut attrs = BTreeMap::new();
    while tokens.get(*pos) == Some(&DotTok::LBracket) {
        *pos += 1;
        while *pos < tokens.len() && tokens[*pos] != DotTok::RBracket {
            if matches!(tokens[*pos], DotTok::Comma | DotTok::Semi) {
                *pos += 1;
                continue;
            }
            let key = match &tokens[*pos] {
                DotTok::Ident(s) | DotTok::Str(s) => s.to_ascii_lowercase(),
                _ => {
                    *pos += 1;
                    continue;
                }
            };
            *pos += 1;
            if tokens.get(*pos) == Some(&DotTok::Eq) {
                *pos += 1;
                if let Some(DotTok::Ident(v) | DotTok::Str(v)) = tokens.get(*pos) {
                    attrs.insert(key, v.clone());
                    *pos += 1;
                }
            }
        }
        if tokens.get(*pos) == Some(&DotTok::RBracket) {
            *pos += 1;
        }
    }
    attrs
}

fn dot_shape_from_attrs(attrs: &BTreeMap<String, String>) -> Option<NodeShape> {
    if let Some(shape) = attrs.get("shape") {
        let s = shape.to_ascii_lowercase();
        return Some(match s.as_str() {
            "box" | "rect" | "rectangle" | "square" | "record" | "mrecord" | "folder"
            | "component" | "note" | "tab" | "box3d" => NodeShape::Box,
            "diamond" | "mdiamond" | "hexagon" | "pentagon" | "octagon" | "septagon" => {
                NodeShape::Diamond
            }
            "circle" | "doublecircle" | "mcircle" | "point" | "ellipse" | "oval" => {
                NodeShape::Circle
            }
            "stadium" | "pill" | "cylinder" | "cds" | "terminator" => NodeShape::Stadium,
            _ => NodeShape::Rounded,
        });
    }
    if let Some(style) = attrs.get("style") {
        if style.to_ascii_lowercase().contains("rounded") {
            return Some(NodeShape::Rounded);
        }
    }
    None
}

fn dot_edge_style_from_attrs(attrs: &BTreeMap<String, String>) -> EdgeStyle {
    if let Some(style) = attrs.get("style") {
        let low = style.to_ascii_lowercase();
        if low.contains("dashed") || low.contains("dotted") {
            return EdgeStyle::Dashed;
        }
        if low.contains("bold") {
            return EdgeStyle::Thick;
        }
    }
    EdgeStyle::Solid
}

fn clean_dot_node_id(raw: &str, was_quoted: bool) -> String {
    if was_quoted {
        raw.trim().to_owned()
    } else {
        raw.split(':').next().unwrap_or(raw).trim().to_owned()
    }
}

fn parse_dot_endpoint_group(
    tokens: &[DotTok],
    pos: &mut usize,
    builder: &mut GraphBuilder,
    cluster: Option<usize>,
) -> Vec<usize> {
    let mut ids = Vec::new();
    if tokens.get(*pos) == Some(&DotTok::LBrace) {
        *pos += 1;
        while *pos < tokens.len() && tokens[*pos] != DotTok::RBrace {
            match &tokens[*pos] {
                DotTok::Ident(s) => {
                    let id = clean_dot_node_id(s, false);
                    *pos += 1;
                    if tokens.get(*pos) == Some(&DotTok::Eq) {
                        *pos += 2;
                        continue;
                    }
                    if !id.is_empty() {
                        ids.push(builder.ensure_node(&id, None, None, cluster));
                    }
                }
                DotTok::Str(s) => {
                    let id = clean_dot_node_id(s, true);
                    *pos += 1;
                    if !id.is_empty() {
                        ids.push(builder.ensure_node(&id, None, None, cluster));
                    }
                }
                _ => {
                    *pos += 1;
                }
            }
        }
        if tokens.get(*pos) == Some(&DotTok::RBrace) {
            *pos += 1;
        }
    } else if let Some(tok) = tokens.get(*pos) {
        match tok {
            DotTok::Ident(s) => {
                let id = clean_dot_node_id(s, false);
                *pos += 1;
                if !id.is_empty() {
                    ids.push(builder.ensure_node(&id, None, None, cluster));
                }
            }
            DotTok::Str(s) => {
                let id = clean_dot_node_id(s, true);
                *pos += 1;
                if !id.is_empty() {
                    ids.push(builder.ensure_node(&id, None, None, cluster));
                }
            }
            _ => {}
        }
    }
    ids
}

fn parse_dot_block(
    tokens: &[DotTok],
    pos: &mut usize,
    builder: &mut GraphBuilder,
    directed: bool,
    cluster: Option<usize>,
) {
    while *pos < tokens.len() {
        match &tokens[*pos] {
            DotTok::RBrace => {
                *pos += 1;
                return;
            }
            DotTok::Semi | DotTok::Comma => {
                *pos += 1;
                continue;
            }
            DotTok::Ident(kw) if kw.eq_ignore_ascii_case("subgraph") => {
                *pos += 1;
                let mut sub_name = String::new();
                if let Some(DotTok::Ident(n) | DotTok::Str(n)) = tokens.get(*pos) {
                    sub_name = n.clone();
                    *pos += 1;
                }
                if tokens.get(*pos) == Some(&DotTok::LBrace) {
                    *pos += 1;
                    let is_cluster = sub_name.to_ascii_lowercase().starts_with("cluster")
                        || !sub_name.is_empty();
                    let next_cluster = if is_cluster {
                        let nice = sub_name
                            .strip_prefix("cluster_")
                            .or_else(|| sub_name.strip_prefix("cluster"))
                            .unwrap_or(&sub_name)
                            .replace('_', " ")
                            .trim()
                            .to_owned();
                        let label = if nice.is_empty() {
                            format!("Group {}", builder.clusters.len() + 1)
                        } else {
                            nice
                        };
                        Some(builder.add_cluster(label))
                    } else {
                        cluster
                    };
                    parse_dot_block(tokens, pos, builder, directed, next_cluster);
                }
                continue;
            }
            DotTok::Ident(kw)
                if kw.eq_ignore_ascii_case("graph")
                    || kw.eq_ignore_ascii_case("node")
                    || kw.eq_ignore_ascii_case("edge") =>
            {
                let is_graph = kw.eq_ignore_ascii_case("graph");
                if tokens.get(*pos + 1) == Some(&DotTok::LBracket) {
                    *pos += 1;
                    let attrs = parse_dot_attrs(tokens, pos);
                    if is_graph {
                        apply_dot_graph_attrs(&attrs, builder, cluster);
                    }
                    continue;
                }
            }
            DotTok::LBrace => {
                // Anonymous block `{ rank=same; a; b; }` or edge source group `{ a b } -> c`
                let saved = *pos;
                let group_nodes = parse_dot_endpoint_group(tokens, pos, builder, cluster);
                if matches!(tokens.get(*pos), Some(DotTok::Arrow | DotTok::DashDash)) {
                    parse_dot_edge_chain(tokens, pos, builder, directed, cluster, group_nodes);
                } else {
                    // Re-parse as ordinary nested block if it wasn't an edge group.
                    *pos = saved + 1;
                    parse_dot_block(tokens, pos, builder, directed, cluster);
                }
                continue;
            }
            _ => {}
        }

        // Bare attribute assignment `key = value`
        if let Some(DotTok::Ident(k) | DotTok::Str(k)) = tokens.get(*pos) {
            if tokens.get(*pos + 1) == Some(&DotTok::Eq) {
                let key = k.to_ascii_lowercase();
                *pos += 2;
                if let Some(DotTok::Ident(v) | DotTok::Str(v)) = tokens.get(*pos) {
                    let mut single = BTreeMap::new();
                    single.insert(key, v.clone());
                    apply_dot_graph_attrs(&single, builder, cluster);
                    *pos += 1;
                }
                continue;
            }
        }

        // Node statement or edge statement
        let (first_id, was_quoted) = match tokens.get(*pos) {
            Some(DotTok::Ident(s)) => (clean_dot_node_id(s, false), false),
            Some(DotTok::Str(s)) => (clean_dot_node_id(s, true), true),
            _ => {
                *pos += 1;
                continue;
            }
        };
        *pos += 1;
        if first_id.is_empty() {
            continue;
        }
        let _ = was_quoted;

        if matches!(tokens.get(*pos), Some(DotTok::Arrow | DotTok::DashDash)) {
            let first_idx = builder.ensure_node(&first_id, None, None, cluster);
            parse_dot_edge_chain(tokens, pos, builder, directed, cluster, vec![first_idx]);
        } else {
            let attrs = parse_dot_attrs(tokens, pos);
            let label = attrs.get("label").cloned();
            let shape = dot_shape_from_attrs(&attrs);
            builder.ensure_node(&first_id, label, shape, cluster);
        }
    }
}

fn apply_dot_graph_attrs(
    attrs: &BTreeMap<String, String>,
    builder: &mut GraphBuilder,
    cluster: Option<usize>,
) {
    if let Some(rd) = attrs.get("rankdir") {
        let up = rd.to_ascii_uppercase();
        if up == "LR" || up == "RL" {
            builder.default_dir = LayoutDir::LR;
        } else if up == "TB" || up == "BT" {
            builder.default_dir = LayoutDir::TB;
        }
    }
    if let Some(lbl) = attrs.get("label") {
        let trimmed = lbl.trim();
        if !trimmed.is_empty() {
            if let Some(cid) = cluster {
                builder.clusters[cid].label = trimmed.to_owned();
            } else {
                builder.title = Some(trimmed.to_owned());
            }
        }
    }
}

fn parse_dot_edge_chain(
    tokens: &[DotTok],
    pos: &mut usize,
    builder: &mut GraphBuilder,
    graph_directed: bool,
    cluster: Option<usize>,
    first_group: Vec<usize>,
) {
    let mut chain: Vec<(Vec<usize>, bool)> = Vec::new();
    let mut current = first_group;
    while matches!(tokens.get(*pos), Some(DotTok::Arrow | DotTok::DashDash)) {
        let op_directed = tokens[*pos] == DotTok::Arrow || graph_directed;
        *pos += 1;
        let next_group = parse_dot_endpoint_group(tokens, pos, builder, cluster);
        if next_group.is_empty() {
            break;
        }
        chain.push((current, op_directed));
        current = next_group;
    }
    let attrs = parse_dot_attrs(tokens, pos);
    let edge_label = attrs.get("label").cloned();
    let style = dot_edge_style_from_attrs(&attrs);
    let dir_attr = attrs.get("dir").map(|s| s.to_ascii_lowercase());
    let bidirectional = dir_attr.as_deref() == Some("both");
    let force_undirected = dir_attr.as_deref() == Some("none");

    for i in 0..chain.len() {
        let (ref src_group, op_dir) = chain[i];
        let dst_group = if i + 1 < chain.len() {
            &chain[i + 1].0
        } else {
            &current
        };
        let is_dir = if force_undirected { false } else { op_dir };
        for &u in src_group {
            for &v in dst_group {
                builder.add_edge(u, v, edge_label.clone(), style, is_dir, bidirectional);
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Mermaid Parser (Flowchart, Sequence, State, Class, ER)
// ---------------------------------------------------------------------------

fn strip_frontmatter_only(source: &str) -> (&str, Option<String>) {
    let trimmed = source.trim_start_matches('\u{feff}');
    if let Some(rest) = trimmed.strip_prefix("---\n").or_else(|| trimmed.strip_prefix("---\r\n")) {
        if let Some(end_idx) = rest.find("\n---") {
            let header = &rest[..end_idx];
            let mut title = None;
            for line in header.lines() {
                if let Some(val) = line.trim().strip_prefix("title:") {
                    let t = val.trim().trim_matches('"').trim_matches('\'').to_owned();
                    if !t.is_empty() {
                        title = Some(t);
                    }
                }
            }
            let after = &rest[end_idx + 4..];
            let after = after.strip_prefix('\r').unwrap_or(after);
            let after = after.strip_prefix('\n').unwrap_or(after);
            return (after, title);
        }
    }
    (trimmed, None)
}

fn strip_mermaid_comment(line: &str) -> &str {
    let mut in_quotes = false;
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'"' {
            in_quotes = !in_quotes;
        } else if !in_quotes && bytes[i] == b'%' && i + 1 < bytes.len() && bytes[i + 1] == b'%' {
            return &line[..i];
        }
        i += 1;
    }
    line
}

fn parse_mermaid(source: &str) -> Result<(DiagramFlavor, DiagramModel), String> {
    let (body, fm_title) = strip_frontmatter_only(source);
    let mut lines = body.lines().peekable();

    let mut header_line = None;
    while let Some(raw) = lines.next() {
        let cleaned = strip_mermaid_comment(raw).trim();
        if cleaned.is_empty() {
            continue;
        }
        header_line = Some(cleaned);
        break;
    }
    let Some(header) = header_line else {
        return Err("Empty Mermaid diagram.".into());
    };
    let lower = header.to_ascii_lowercase();
    let remaining: Vec<&str> = lines.collect();

    if lower.starts_with("sequencediagram") {
        let model = parse_mermaid_sequence(&remaining, fm_title)?;
        return Ok((DiagramFlavor::MermaidSequence, DiagramModel::Sequence(model)));
    }
    if lower.starts_with("flowchart") || lower.starts_with("graph") {
        let dir = parse_mermaid_direction(header).unwrap_or(LayoutDir::TB);
        let model = parse_mermaid_flowchart(&remaining, dir, fm_title)?;
        return Ok((DiagramFlavor::MermaidFlowchart, DiagramModel::Graph(model)));
    }
    if lower.starts_with("statediagram") {
        let model = parse_mermaid_state(&remaining, fm_title)?;
        return Ok((DiagramFlavor::MermaidState, DiagramModel::Graph(model)));
    }
    if lower.starts_with("classdiagram") {
        let model = parse_mermaid_class(&remaining, fm_title)?;
        return Ok((DiagramFlavor::MermaidClass, DiagramModel::Graph(model)));
    }
    if lower.starts_with("erdiagram") {
        let model = parse_mermaid_er(&remaining, fm_title)?;
        return Ok((DiagramFlavor::MermaidEr, DiagramModel::Graph(model)));
    }

    Err("Unrecognized Mermaid diagram header.".into())
}

fn parse_mermaid_direction(line: &str) -> Option<LayoutDir> {
    let mut parts = line.split_whitespace();
    let _kw = parts.next()?;
    let dir = parts.next()?.trim_end_matches(';').to_ascii_uppercase();
    match dir.as_str() {
        "LR" | "RL" => Some(LayoutDir::LR),
        "TB" | "TD" | "BT" => Some(LayoutDir::TB),
        _ => None,
    }
}

fn split_statements_semicolon(line: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut start = 0usize;
    let mut in_quotes = false;
    let mut sq = 0i32;
    let mut paren = 0i32;
    let mut brace = 0i32;

    for (idx, ch) in line.char_indices() {
        match ch {
            '"' => in_quotes = !in_quotes,
            '[' if !in_quotes => sq += 1,
            ']' if !in_quotes => sq = (sq - 1).max(0),
            '(' if !in_quotes => paren += 1,
            ')' if !in_quotes => paren = (paren - 1).max(0),
            '{' if !in_quotes => brace += 1,
            '}' if !in_quotes => brace = (brace - 1).max(0),
            ';' if !in_quotes && sq == 0 && paren == 0 && brace == 0 => {
                let slice = line[start..idx].trim();
                if !slice.is_empty() {
                    parts.push(slice);
                }
                start = idx + 1;
            }
            _ => {}
        }
    }
    let tail = line[start..].trim();
    if !tail.is_empty() {
        parts.push(tail);
    }
    parts
}

fn clean_mermaid_label(raw: &str) -> String {
    let t = raw.trim();
    let unquoted = t
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .unwrap_or(t);
    unquoted
        .replace("<br/>", "\n")
        .replace("<br />", "\n")
        .replace("<br>", "\n")
        .replace("\\n", "\n")
        .trim()
        .to_owned()
}

fn parse_mermaid_node_spec(raw: &str) -> Option<(String, Option<String>, Option<NodeShape>)> {
    // Strip optional `:::className` suffix.
    let s = raw.trim().split(":::").next().unwrap_or("").trim();
    if s.is_empty() {
        return None;
    }

    let mut id_end = s.len();
    for (idx, ch) in s.char_indices() {
        if matches!(ch, '[' | '(' | '{') {
            id_end = idx;
            break;
        }
    }
    let id = s[..id_end].trim();
    if id.is_empty() {
        return None;
    }
    let rest = s[id_end..].trim();
    if rest.is_empty() {
        return Some((id.to_owned(), None, None));
    }

    let (inner, shape) = if let Some(x) = rest.strip_prefix("([").and_then(|r| r.strip_suffix("])")) {
        (x, NodeShape::Stadium)
    } else if let Some(x) = rest.strip_prefix("(((").and_then(|r| r.strip_suffix(")))")) {
        (x, NodeShape::Circle)
    } else if let Some(x) = rest.strip_prefix("((").and_then(|r| r.strip_suffix("))")) {
        (x, NodeShape::Circle)
    } else if let Some(x) = rest.strip_prefix("{{").and_then(|r| r.strip_suffix("}}")) {
        (x, NodeShape::Diamond)
    } else if let Some(x) = rest.strip_prefix("[(").and_then(|r| r.strip_suffix(")]")) {
        (x, NodeShape::Stadium)
    } else if let Some(x) = rest.strip_prefix("[[").and_then(|r| r.strip_suffix("]]")) {
        (x, NodeShape::Box)
    } else if let Some(x) = rest.strip_prefix("[/").and_then(|r| r.strip_suffix("/]")) {
        (x, NodeShape::Box)
    } else if let Some(x) = rest.strip_prefix("[\\").and_then(|r| r.strip_suffix("\\]")) {
        (x, NodeShape::Box)
    } else if let Some(x) = rest.strip_prefix('[').and_then(|r| r.strip_suffix(']')) {
        (x, NodeShape::Box)
    } else if let Some(x) = rest.strip_prefix('(').and_then(|r| r.strip_suffix(')')) {
        (x, NodeShape::Rounded)
    } else if let Some(x) = rest.strip_prefix('{').and_then(|r| r.strip_suffix('}')) {
        (x, NodeShape::Diamond)
    } else {
        return Some((id.to_owned(), None, None));
    };

    Some((id.to_owned(), Some(clean_mermaid_label(inner)), Some(shape)))
}

#[derive(Clone, Debug)]
struct MermaidArrow {
    label: Option<String>,
    style: EdgeStyle,
    directed: bool,
    bidirectional: bool,
}

fn match_mermaid_arrow_at(s: &str) -> Option<(usize, MermaidArrow)> {
    // Inline labeled arrows first: `-- text -->`, `-. text .->`, `== text ==>`, `-- text ---`
    if let Some(rest) = s.strip_prefix("-. ") {
        if let Some(end_pos) = rest.find(" .->") {
            let lbl = clean_mermaid_label(&rest[..end_pos]);
            return Some((
                3 + end_pos + 4,
                MermaidArrow {
                    label: Some(lbl),
                    style: EdgeStyle::Dashed,
                    directed: true,
                    bidirectional: false,
                },
            ));
        }
    }
    if let Some(rest) = s.strip_prefix("== ") {
        if let Some(end_pos) = rest.find(" ==>") {
            let lbl = clean_mermaid_label(&rest[..end_pos]);
            return Some((
                3 + end_pos + 4,
                MermaidArrow {
                    label: Some(lbl),
                    style: EdgeStyle::Thick,
                    directed: true,
                    bidirectional: false,
                },
            ));
        }
    }
    if let Some(rest) = s.strip_prefix("-- ") {
        if let Some(end_pos) = rest.find(" -->") {
            let lbl = clean_mermaid_label(&rest[..end_pos]);
            return Some((
                3 + end_pos + 4,
                MermaidArrow {
                    label: Some(lbl),
                    style: EdgeStyle::Solid,
                    directed: true,
                    bidirectional: false,
                },
            ));
        }
        if let Some(end_pos) = rest.find(" ---") {
            let lbl = clean_mermaid_label(&rest[..end_pos]);
            return Some((
                3 + end_pos + 4,
                MermaidArrow {
                    label: Some(lbl),
                    style: EdgeStyle::Solid,
                    directed: false,
                    bidirectional: false,
                },
            ));
        }
    }

    // Standard connectors (longest first).
    let connectors: &[(&str, EdgeStyle, bool, bool)] = &[
        ("<-->", EdgeStyle::Solid, true, true),
        ("<-.->", EdgeStyle::Dashed, true, true),
        ("<==>", EdgeStyle::Thick, true, true),
        ("-.->", EdgeStyle::Dashed, true, false),
        ("-..->", EdgeStyle::Dashed, true, false),
        ("===>", EdgeStyle::Thick, true, false),
        ("==>", EdgeStyle::Thick, true, false),
        ("===", EdgeStyle::Thick, false, false),
        ("--->", EdgeStyle::Solid, true, false),
        ("-->", EdgeStyle::Solid, true, false),
        ("--o", EdgeStyle::Solid, true, false),
        ("--x", EdgeStyle::Solid, true, false),
        ("o--o", EdgeStyle::Solid, false, true),
        ("x--x", EdgeStyle::Solid, false, true),
        ("-.-", EdgeStyle::Dashed, false, false),
        ("---", EdgeStyle::Solid, false, false),
    ];

    for &(pat, style, directed, bidirectional) in connectors {
        if let Some(after) = s.strip_prefix(pat) {
            let mut consumed = pat.len();
            let mut label = None;
            let trimmed_after = after.trim_start();
            let ws_skip = after.len() - trimmed_after.len();
            if let Some(pipe_rest) = trimmed_after.strip_prefix('|') {
                if let Some(close_pipe) = pipe_rest.find('|') {
                    label = Some(clean_mermaid_label(&pipe_rest[..close_pipe]));
                    consumed += ws_skip + 1 + close_pipe + 1;
                }
            }
            return Some((
                consumed,
                MermaidArrow {
                    label,
                    style,
                    directed,
                    bidirectional,
                },
            ));
        }
    }
    None
}

fn split_mermaid_edge_chain(stmt: &str) -> (Vec<&str>, Vec<MermaidArrow>) {
    let mut segments = Vec::new();
    let mut arrows = Vec::new();
    let mut seg_start = 0usize;
    let mut i = 0usize;
    let bytes = stmt.as_bytes();
    let mut in_quotes = false;
    let mut sq = 0i32;
    let mut paren = 0i32;
    let mut brace = 0i32;

    while i < bytes.len() {
        let ch = stmt[i..].chars().next().unwrap();
        if ch == '"' {
            in_quotes = !in_quotes;
            i += 1;
            continue;
        }
        if !in_quotes {
            match ch {
                '[' => {
                    sq += 1;
                    i += 1;
                    continue;
                }
                ']' => {
                    sq = (sq - 1).max(0);
                    i += 1;
                    continue;
                }
                '(' => {
                    paren += 1;
                    i += 1;
                    continue;
                }
                ')' => {
                    paren = (paren - 1).max(0);
                    i += 1;
                    continue;
                }
                '{' => {
                    brace += 1;
                    i += 1;
                    continue;
                }
                '}' => {
                    brace = (brace - 1).max(0);
                    i += 1;
                    continue;
                }
                _ => {}
            }
            if sq == 0 && paren == 0 && brace == 0 {
                if let Some((len, arrow)) = match_mermaid_arrow_at(&stmt[i..]) {
                    let left = stmt[seg_start..i].trim();
                    if !left.is_empty() {
                        segments.push(left);
                        arrows.push(arrow);
                        i += len;
                        seg_start = i;
                        continue;
                    }
                }
            }
        }
        i += ch.len_utf8();
    }
    let tail = stmt[seg_start..].trim();
    if !tail.is_empty() {
        segments.push(tail);
    }
    (segments, arrows)
}

fn parse_mermaid_node_group(
    segment: &str,
    builder: &mut GraphBuilder,
    cluster: Option<usize>,
) -> Vec<usize> {
    let mut ids = Vec::new();
    let mut start = 0usize;
    let mut in_quotes = false;
    let mut depth = 0i32;
    for (idx, ch) in segment.char_indices() {
        match ch {
            '"' => in_quotes = !in_quotes,
            '[' | '(' | '{' if !in_quotes => depth += 1,
            ']' | ')' | '}' if !in_quotes => depth = (depth - 1).max(0),
            '&' if !in_quotes && depth == 0 => {
                if let Some((id, lbl, sh)) = parse_mermaid_node_spec(&segment[start..idx]) {
                    ids.push(builder.ensure_node(&id, lbl, sh, cluster));
                }
                start = idx + 1;
            }
            _ => {}
        }
    }
    if let Some((id, lbl, sh)) = parse_mermaid_node_spec(&segment[start..]) {
        ids.push(builder.ensure_node(&id, lbl, sh, cluster));
    }
    ids
}

fn parse_mermaid_flowchart(
    lines: &[&str],
    default_dir: LayoutDir,
    title: Option<String>,
) -> Result<GraphModel, String> {
    let mut builder = GraphBuilder::new();
    builder.default_dir = default_dir;
    builder.title = title;
    let mut cluster_stack: Vec<usize> = Vec::new();

    for raw in lines {
        let cleaned = strip_mermaid_comment(raw).trim();
        if cleaned.is_empty() {
            continue;
        }
        for stmt in split_statements_semicolon(cleaned) {
            let lower = stmt.to_ascii_lowercase();
            if lower.starts_with("classdef ")
                || lower.starts_with("class ")
                || lower.starts_with("style ")
                || lower.starts_with("linkstyle ")
                || lower.starts_with("click ")
                || lower.starts_with("acctitle")
                || lower.starts_with("accdescr")
            {
                continue;
            }
            if lower.starts_with("direction ") {
                if let Some(d) = parse_mermaid_direction(stmt) {
                    if cluster_stack.is_empty() {
                        builder.default_dir = d;
                    }
                }
                continue;
            }
            if lower == "end" {
                cluster_stack.pop();
                continue;
            }
            if let Some(rest) = stmt
                .strip_prefix("subgraph ")
                .or_else(|| stmt.strip_prefix("SUBGRAPH "))
            {
                let rest = rest.trim();
                let clabel = if let Some(b_start) = rest.find('[') {
                    let label_part = rest[b_start + 1..].trim().trim_end_matches(']');
                    let cleaned = clean_mermaid_label(label_part);
                    if cleaned.is_empty() {
                        format!("Group {}", builder.clusters.len() + 1)
                    } else {
                        cleaned
                    }
                } else {
                    let cleaned = clean_mermaid_label(rest);
                    if cleaned.is_empty() {
                        format!("Group {}", builder.clusters.len() + 1)
                    } else {
                        cleaned
                    }
                };
                let cid = builder.add_cluster(clabel);
                cluster_stack.push(cid);
                continue;
            }

            let active_cluster = cluster_stack.last().copied();
            let (segments, arrows) = split_mermaid_edge_chain(stmt);
            if arrows.is_empty() {
                if let Some(seg) = segments.first() {
                    let _ = parse_mermaid_node_group(seg, &mut builder, active_cluster);
                }
            } else {
                let mut groups: Vec<Vec<usize>> = Vec::with_capacity(segments.len());
                for seg in &segments {
                    groups.push(parse_mermaid_node_group(seg, &mut builder, active_cluster));
                }
                for (idx, arrow) in arrows.iter().enumerate() {
                    if let (Some(src_g), Some(dst_g)) = (groups.get(idx), groups.get(idx + 1)) {
                        for &u in src_g {
                            for &v in dst_g {
                                builder.add_edge(
                                    u,
                                    v,
                                    arrow.label.clone(),
                                    arrow.style,
                                    arrow.directed,
                                    arrow.bidirectional,
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    builder.finish()
}

fn parse_mermaid_sequence(lines: &[&str], title: Option<String>) -> Result<SequenceModel, String> {
    let mut participants: Vec<SeqParticipant> = Vec::new();
    let mut p_index: HashMap<String, usize> = HashMap::new();
    let mut messages: Vec<SeqMessage> = Vec::new();
    let mut bands: Vec<SeqBand> = Vec::new();
    let mut notes: Vec<SeqNote> = Vec::new();
    let mut open_bands: Vec<(String, String, usize)> = Vec::new();
    let mut autonumber = false;
    let mut seq_title = title;

    let ensure_participant = |id: &str,
                              label: Option<&str>,
                              is_actor: bool,
                              participants: &mut Vec<SeqParticipant>,
                              p_index: &mut HashMap<String, usize>|
     -> usize {
        let key = id.trim();
        if let Some(&idx) = p_index.get(key) {
            if let Some(lbl) = label {
                if !lbl.trim().is_empty() {
                    participants[idx].label = clean_mermaid_label(lbl);
                }
            }
            if is_actor {
                participants[idx].is_actor = true;
            }
            return idx;
        }
        let idx = participants.len();
        participants.push(SeqParticipant {
            id: key.to_owned(),
            label: label
                .map(clean_mermaid_label)
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| key.to_owned()),
            is_actor,
        });
        p_index.insert(key.to_owned(), idx);
        idx
    };

    for raw in lines {
        let line = strip_mermaid_comment(raw).trim();
        if line.is_empty() {
            continue;
        }
        let lower = line.to_ascii_lowercase();
        if lower == "autonumber" {
            autonumber = true;
            continue;
        }
        if let Some(rest) = line.strip_prefix("title:").or_else(|| line.strip_prefix("Title:")) {
            let t = rest.trim();
            if !t.is_empty() {
                seq_title = Some(t.to_owned());
            }
            continue;
        }
        if lower.starts_with("activate ")
            || lower.starts_with("deactivate ")
            || lower.starts_with("box ")
            || lower.starts_with("create ")
            || lower.starts_with("destroy ")
        {
            continue;
        }
        if lower.starts_with("participant ") || lower.starts_with("actor ") {
            let is_actor = lower.starts_with("actor ");
            let rest = if is_actor {
                &line[6..]
            } else {
                &line[12..]
            }
            .trim();
            if let Some(as_pos) = rest.find(" as ") {
                let id = rest[..as_pos].trim();
                let lbl = rest[as_pos + 4..].trim();
                ensure_participant(id, Some(lbl), is_actor, &mut participants, &mut p_index);
            } else if !rest.is_empty() {
                ensure_participant(rest, None, is_actor, &mut participants, &mut p_index);
            }
            continue;
        }
        // Control blocks
        let mut matched_band = false;
        for kw in ["loop", "alt", "opt", "par", "critical", "rect"] {
            if lower == kw || lower.starts_with(&format!("{kw} ")) {
                let lbl = line[kw.len()..].trim().to_owned();
                open_bands.push((kw.to_ascii_uppercase(), lbl, messages.len()));
                matched_band = true;
                break;
            }
        }
        if matched_band {
            continue;
        }
        if lower == "else" || lower.starts_with("else ") || lower == "and" || lower.starts_with("and ") {
            if let Some((kind, label, start_row)) = open_bands.pop() {
                let end_row = messages.len().saturating_sub(1);
                if messages.len() > start_row {
                    bands.push(SeqBand {
                        kind,
                        label,
                        start_row,
                        end_row,
                    });
                }
                let next_kw = if lower.starts_with("else") { "ELSE" } else { "AND" };
                let rest = line.split_once(' ').map(|(_, r)| r.trim()).unwrap_or("");
                open_bands.push((next_kw.to_owned(), rest.to_owned(), messages.len()));
            }
            continue;
        }
        if lower == "end" {
            if let Some((kind, label, start_row)) = open_bands.pop() {
                if messages.len() > start_row {
                    bands.push(SeqBand {
                        kind,
                        label,
                        start_row,
                        end_row: messages.len() - 1,
                    });
                }
            }
            continue;
        }
        // Notes: `Note over A,B: text`, `Note right of A: text`
        if lower.starts_with("note ") {
            if let Some((head, body)) = line.split_once(':') {
                let h = head[5..].trim();
                let target_spec = h
                    .strip_prefix("over ")
                    .or_else(|| h.strip_prefix("right of "))
                    .or_else(|| h.strip_prefix("left of "))
                    .unwrap_or(h)
                    .trim();
                let mut targets = target_spec.split(',').map(str::trim).filter(|s| !s.is_empty());
                if let Some(first) = targets.next() {
                    let from = ensure_participant(first, None, false, &mut participants, &mut p_index);
                    let to = targets
                        .next()
                        .map(|t| ensure_participant(t, None, false, &mut participants, &mut p_index))
                        .unwrap_or(from);
                    notes.push(SeqNote {
                        row: messages.len(),
                        from,
                        to,
                        text: clean_mermaid_label(body),
                    });
                }
            }
            continue;
        }

        // Message arrows: longest first
        let arrow_specs: &[(&str, bool, bool, bool)] = &[
            ("-->>", true, false, false),
            ("->>", false, false, false),
            ("-->", true, false, false),
            ("->", false, false, false),
            ("--x", true, false, true),
            ("-x", false, false, true),
            ("--)", true, true, false),
            ("-)", false, true, false),
        ];
        for &(pat, dashed, async_arrow, cross_end) in arrow_specs {
            if let Some(pos) = line.find(pat) {
                let left = line[..pos].trim();
                let right_all = line[pos + pat.len()..].trim();
                let (right_raw, msg_text) = match right_all.split_once(':') {
                    Some((r, m)) => (r.trim(), clean_mermaid_label(m)),
                    None => (right_all, String::new()),
                };
                // Strip leading `+` or `-` activation shorthand on target participant.
                let right = right_raw
                    .strip_prefix('+')
                    .or_else(|| right_raw.strip_prefix('-'))
                    .unwrap_or(right_raw)
                    .trim();
                if !left.is_empty() && !right.is_empty() {
                    let from =
                        ensure_participant(left, None, false, &mut participants, &mut p_index);
                    let to =
                        ensure_participant(right, None, false, &mut participants, &mut p_index);
                    messages.push(SeqMessage {
                        from,
                        to,
                        label: msg_text,
                        dashed,
                        async_arrow,
                        cross_end,
                    });
                }
                break;
            }
        }
    }

    if participants.is_empty() {
        return Err("Sequence diagram contains no participants.".into());
    }

    Ok(SequenceModel {
        title: seq_title,
        autonumber,
        participants,
        messages,
        bands,
        notes,
    })
}

fn parse_mermaid_state(lines: &[&str], title: Option<String>) -> Result<GraphModel, String> {
    let mut builder = GraphBuilder::new();
    builder.title = title;
    let mut cluster_stack: Vec<usize> = Vec::new();

    for raw in lines {
        let line = strip_mermaid_comment(raw).trim();
        if line.is_empty() {
            continue;
        }
        let lower = line.to_ascii_lowercase();
        if lower.starts_with("direction ") {
            if let Some(d) = parse_mermaid_direction(line) {
                builder.default_dir = d;
            }
            continue;
        }
        if line == "}" {
            cluster_stack.pop();
            continue;
        }
        if lower.starts_with("state ") && line.ends_with('{') {
            let name = line[6..line.len() - 1]
                .trim()
                .trim_matches('"')
                .to_owned();
            let cid = builder.add_cluster(name);
            cluster_stack.push(cid);
            continue;
        }
        if lower.starts_with("state ") && line.contains(" as ") {
            let rest = &line[6..];
            if let Some(pos) = rest.find(" as ") {
                let lbl = clean_mermaid_label(rest[..pos].trim());
                let id = rest[pos + 4..].trim();
                builder.ensure_node(id, Some(lbl), Some(NodeShape::Rounded), cluster_stack.last().copied());
            }
            continue;
        }
        if let Some(arrow_pos) = line.find("-->") {
            let left = line[..arrow_pos].trim();
            let right_all = line[arrow_pos + 3..].trim();
            let (right, lbl) = match right_all.split_once(':') {
                Some((r, m)) => (r.trim(), Some(clean_mermaid_label(m))),
                None => (right_all, None),
            };
            let active = cluster_stack.last().copied();
            let u = if left == "[*]" {
                builder.ensure_node("__start__", Some("Start".into()), Some(NodeShape::Circle), active)
            } else {
                builder.ensure_node(left, None, Some(NodeShape::Rounded), active)
            };
            let v = if right == "[*]" {
                builder.ensure_node("__end__", Some("End".into()), Some(NodeShape::Circle), active)
            } else {
                builder.ensure_node(right, None, Some(NodeShape::Rounded), active)
            };
            builder.add_edge(u, v, lbl, EdgeStyle::Solid, true, false);
            continue;
        }
        if let Some((id, desc)) = line.split_once(':') {
            let id = id.trim();
            let desc = desc.trim();
            if !id.is_empty() && !id.contains(' ') {
                let idx = builder.ensure_node(
                    id,
                    Some(format!("{id}\n{desc}")),
                    Some(NodeShape::Rounded),
                    cluster_stack.last().copied(),
                );
                builder.nodes[idx].detail = Some(desc.to_owned());
            }
        }
    }
    builder.finish()
}

fn parse_mermaid_class(lines: &[&str], title: Option<String>) -> Result<GraphModel, String> {
    let mut builder = GraphBuilder::new();
    builder.title = title;
    let mut current_class: Option<(usize, Vec<String>)> = None;

    for raw in lines {
        let line = strip_mermaid_comment(raw).trim();
        if line.is_empty() {
            continue;
        }
        if let Some((idx, ref mut members)) = current_class {
            if line == "}" {
                if !members.is_empty() {
                    let preview: Vec<&str> = members.iter().take(3).map(String::as_str).collect();
                    let extra = members.len().saturating_sub(3);
                    let mut lbl = builder.nodes[idx].id.clone();
                    for m in preview {
                        lbl.push('\n');
                        lbl.push_str(m);
                    }
                    if extra > 0 {
                        lbl.push_str(&format!("\n+{extra} more"));
                    }
                    builder.nodes[idx].label = lbl;
                    builder.nodes[idx].detail = Some(members.join("\n"));
                }
                current_class = None;
                continue;
            }
            members.push(line.to_owned());
            continue;
        }
        let lower = line.to_ascii_lowercase();
        if lower.starts_with("direction ") {
            if let Some(d) = parse_mermaid_direction(line) {
                builder.default_dir = d;
            }
            continue;
        }
        if let Some(rest) = line.strip_prefix("class ") {
            let name = rest.trim_end_matches('{').trim();
            let name = name.split_whitespace().next().unwrap_or(name);
            if !name.is_empty() {
                let idx = builder.ensure_node(name, Some(name.to_owned()), Some(NodeShape::Box), None);
                if line.ends_with('{') {
                    current_class = Some((idx, Vec::new()));
                }
            }
            continue;
        }
        // Class relationship arrows
        let rels: &[(&str, EdgeStyle, bool, bool)] = &[
            ("<|--", EdgeStyle::Solid, true, true),
            ("--|>", EdgeStyle::Solid, true, false),
            ("<|..", EdgeStyle::Dashed, true, true),
            ("..|>", EdgeStyle::Dashed, true, false),
            ("*--", EdgeStyle::Thick, false, false),
            ("--*", EdgeStyle::Thick, false, false),
            ("o--", EdgeStyle::Solid, false, false),
            ("--o", EdgeStyle::Solid, false, false),
            ("-->", EdgeStyle::Solid, true, false),
            ("<--", EdgeStyle::Solid, true, true),
            ("..>", EdgeStyle::Dashed, true, false),
            ("<..", EdgeStyle::Dashed, true, true),
            ("--", EdgeStyle::Solid, false, false),
            ("..", EdgeStyle::Dashed, false, false),
        ];
        for &(pat, style, directed, reverse) in rels {
            if let Some(pos) = line.find(pat) {
                let (before_label, lbl) = match line.split_once(':') {
                    Some((a, b)) => (a, Some(clean_mermaid_label(b))),
                    None => (line, None),
                };
                if pos + pat.len() > before_label.len() {
                    continue;
                }
                let lhs = before_label[..pos].trim();
                let rhs = before_label[pos + pat.len()..].trim();
                let left_id = lhs.split_whitespace().next().unwrap_or("").trim_matches('"');
                let right_id = rhs.split_whitespace().last().unwrap_or("").trim_matches('"');
                if !left_id.is_empty() && !right_id.is_empty() {
                    let a = builder.ensure_node(left_id, None, Some(NodeShape::Box), None);
                    let b = builder.ensure_node(right_id, None, Some(NodeShape::Box), None);
                    if reverse {
                        builder.add_edge(b, a, lbl, style, directed, false);
                    } else {
                        builder.add_edge(a, b, lbl, style, directed, false);
                    }
                }
                break;
            }
        }
    }
    builder.finish()
}

fn parse_mermaid_er(lines: &[&str], title: Option<String>) -> Result<GraphModel, String> {
    let mut builder = GraphBuilder::new();
    builder.title = title;
    let mut in_entity: Option<(usize, Vec<String>)> = None;

    for raw in lines {
        let line = strip_mermaid_comment(raw).trim();
        if line.is_empty() {
            continue;
        }
        if let Some((idx, ref mut fields)) = in_entity {
            if line == "}" {
                if !fields.is_empty() {
                    builder.nodes[idx].detail = Some(fields.join("\n"));
                }
                in_entity = None;
                continue;
            }
            fields.push(line.to_owned());
            continue;
        }
        if line.ends_with('{') {
            let name = line.trim_end_matches('{').trim();
            if !name.is_empty() && !name.contains(' ') {
                let idx = builder.ensure_node(name, Some(name.to_owned()), Some(NodeShape::Box), None);
                in_entity = Some((idx, Vec::new()));
            }
            continue;
        }
        // ER relationship: `ENTITY_A ||--o{ ENTITY_B : "places"`
        let (rel_part, lbl) = match line.split_once(':') {
            Some((r, l)) => (r.trim(), Some(clean_mermaid_label(l))),
            None => (line, None),
        };
        let tokens: Vec<&str> = rel_part.split_whitespace().collect();
        if tokens.len() >= 3 && (tokens[1].contains("--") || tokens[1].contains("..")) {
            let style = if tokens[1].contains("..") {
                EdgeStyle::Dashed
            } else {
                EdgeStyle::Solid
            };
            let a = builder.ensure_node(tokens[0], None, Some(NodeShape::Box), None);
            let b = builder.ensure_node(tokens[2], None, Some(NodeShape::Box), None);
            let full_label = match lbl {
                Some(l) if !l.is_empty() => Some(l),
                _ => Some(tokens[1].to_owned()),
            };
            builder.add_edge(a, b, full_label, style, false, false);
        }
    }
    builder.finish()
}

// ---------------------------------------------------------------------------
// Layered Sugiyama-style Layout Engine (with cycle breaking & grid fallback)
// ---------------------------------------------------------------------------

fn wrap_node_label(label: &str, max_chars: usize) -> Vec<String> {
    let mut lines = Vec::new();
    for raw_line in label.lines() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let mut current = String::new();
        for word in trimmed.split_whitespace() {
            let clean_word = if word.chars().count() > max_chars {
                let truncated: String = word.chars().take(max_chars.saturating_sub(1)).collect();
                format!("{truncated}…")
            } else {
                word.to_owned()
            };
            if current.is_empty() {
                current = clean_word;
            } else if current.chars().count() + 1 + clean_word.chars().count() <= max_chars {
                current.push(' ');
                current.push_str(&clean_word);
            } else {
                lines.push(current);
                current = clean_word;
                if lines.len() >= 3 {
                    break;
                }
            }
        }
        if !current.is_empty() && lines.len() < 4 {
            lines.push(current);
        }
        if lines.len() >= 4 {
            break;
        }
    }
    if lines.is_empty() {
        lines.push("•".into());
    }
    lines
}

fn measure_node(node: &GraphNode) -> (Vec2, Vec<String>) {
    let lines = wrap_node_label(&node.label, 20);
    let max_chars = lines.iter().map(|l| l.chars().count()).max().unwrap_or(1);
    let base_w = (max_chars as f32 * 7.8_f32 + 32.0_f32).clamp(96.0_f32, 224.0_f32);
    let base_h = (lines.len() as f32 * 16.5_f32 + 22.0_f32).clamp(40.0_f32, 98.0_f32);
    let size = match node.shape {
        NodeShape::Diamond => egui::vec2(
            (base_w * 1.28_f32).min(256.0_f32),
            (base_h * 1.46_f32).min(126.0_f32),
        ),
        NodeShape::Circle => {
            let d = base_w.max(base_h).clamp(56.0_f32, 120.0_f32);
            egui::vec2(d, d)
        }
        NodeShape::Stadium => egui::vec2(base_w + 18.0_f32, base_h),
        NodeShape::Box | NodeShape::Rounded => egui::vec2(base_w, base_h),
    };
    (size, lines)
}

fn compute_graph_layout(model: &GraphModel, dir: LayoutDir) -> GraphLayout {
    let n = model.nodes.len();
    let mut node_sizes = Vec::with_capacity(n);
    let mut node_lines = Vec::with_capacity(n);
    for node in &model.nodes {
        let (sz, lines) = measure_node(node);
        node_sizes.push(sz);
        node_lines.push(lines);
    }

    // 1. Cycle breaking via deterministic DFS.
    let mut out_edges: Vec<Vec<(usize, usize)>> = vec![Vec::new(); n];
    let mut in_deg = vec![0usize; n];
    for (ei, e) in model.edges.iter().enumerate() {
        if e.from < n && e.to < n {
            out_edges[e.from].push((e.to, ei));
            in_deg[e.to] += 1;
        }
    }
    let mut back_edge = vec![false; model.edges.len()];
    let mut color = vec![0u8; n]; // 0 = unvisited, 1 = visiting, 2 = done
    let mut roots: Vec<usize> = (0..n).filter(|&i| in_deg[i] == 0).collect();
    for i in 0..n {
        if in_deg[i] > 0 {
            roots.push(i);
        }
    }
    for start in roots {
        if color[start] != 0 {
            continue;
        }
        let mut stack: Vec<(usize, usize)> = vec![(start, 0)];
        color[start] = 1;
        while let Some((u, next_idx)) = stack.pop() {
            if next_idx < out_edges[u].len() {
                stack.push((u, next_idx + 1));
                let (v, ei) = out_edges[u][next_idx];
                if u == v || color[v] == 1 {
                    back_edge[ei] = true;
                } else if color[v] == 0 {
                    color[v] = 1;
                    stack.push((v, 0));
                }
            } else {
                color[u] = 2;
            }
        }
    }

    // 2. Topological longest-path rank assignment (with clean grid fallback for edgeless clouds).
    let dag_edges: Vec<(usize, usize)> = model
        .edges
        .iter()
        .enumerate()
        .filter(|(ei, e)| !back_edge[*ei] && e.from != e.to && e.from < n && e.to < n)
        .map(|(_, e)| (e.from, e.to))
        .collect();

    let mut ranks: Vec<Vec<usize>>;
    if dag_edges.is_empty() && n > 4 {
        // Balanced grid fallback for edgeless node sets.
        let cols = (n as f32).sqrt().ceil().max(1.0_f32) as usize;
        let rows = (n + cols - 1) / cols;
        ranks = vec![Vec::new(); rows];
        for i in 0..n {
            ranks[i / cols].push(i);
        }
    } else {
        let mut dag_out: Vec<Vec<usize>> = vec![Vec::new(); n];
        let mut dag_in = vec![0usize; n];
        for &(u, v) in &dag_edges {
            dag_out[u].push(v);
            dag_in[v] += 1;
        }
        let mut queue: std::collections::VecDeque<usize> = (0..n).filter(|&i| dag_in[i] == 0).collect();
        let mut node_rank = vec![0usize; n];
        while let Some(u) = queue.pop_front() {
            for &v in &dag_out[u] {
                node_rank[v] = node_rank[v].max(node_rank[u] + 1);
                dag_in[v] = dag_in[v].saturating_sub(1);
                if dag_in[v] == 0 {
                    queue.push_back(v);
                }
            }
        }
        let max_rank = node_rank.iter().copied().max().unwrap_or(0);
        ranks = vec![Vec::new(); max_rank + 1];
        for (i, &r) in node_rank.iter().enumerate() {
            ranks[r].push(i);
        }

        // Initial sort inside each rank groups cluster members together cleanly.
        for layer in &mut ranks {
            layer.sort_by_key(|&u| (model.nodes[u].cluster.unwrap_or(usize::MAX), u));
        }

        // 3. Barycenter crossing minimization (4 forward + backward sweeps).
        let mut preds: Vec<Vec<usize>> = vec![Vec::new(); n];
        let mut succs: Vec<Vec<usize>> = vec![Vec::new(); n];
        for &(u, v) in &dag_edges {
            succs[u].push(v);
            preds[v].push(u);
        }
        let mut pos_in_rank = vec![0usize; n];
        for _sweep in 0..4 {
            for layer in &ranks {
                for (p, &u) in layer.iter().enumerate() {
                    pos_in_rank[u] = p;
                }
            }
            // Forward pass
            for r in 1..ranks.len() {
                let mut scored: Vec<(usize, f32, usize)> = ranks[r]
                    .iter()
                    .enumerate()
                    .map(|(cur_p, &u)| {
                        let mut sum = 0.0_f32;
                        let mut cnt = 0usize;
                        for &p in &preds[u] {
                            if node_rank[p] + 1 == r {
                                sum += pos_in_rank[p] as f32;
                                cnt += 1;
                            }
                        }
                        let bary = if cnt > 0 {
                            sum / cnt as f32
                        } else {
                            cur_p as f32
                        };
                        (u, bary, cur_p)
                    })
                    .collect();
                scored.sort_by(|a, b| a.1.total_cmp(&b.1).then_with(|| a.2.cmp(&b.2)));
                ranks[r] = scored.into_iter().map(|(u, _, _)| u).collect();
                for (p, &u) in ranks[r].iter().enumerate() {
                    pos_in_rank[u] = p;
                }
            }
            // Backward pass
            for r in (0..ranks.len().saturating_sub(1)).rev() {
                let mut scored: Vec<(usize, f32, usize)> = ranks[r]
                    .iter()
                    .enumerate()
                    .map(|(cur_p, &u)| {
                        let mut sum = 0.0_f32;
                        let mut cnt = 0usize;
                        for &s in &succs[u] {
                            if node_rank[s] == r + 1 {
                                sum += pos_in_rank[s] as f32;
                                cnt += 1;
                            }
                        }
                        let bary = if cnt > 0 {
                            sum / cnt as f32
                        } else {
                            cur_p as f32
                        };
                        (u, bary, cur_p)
                    })
                    .collect();
                scored.sort_by(|a, b| a.1.total_cmp(&b.1).then_with(|| a.2.cmp(&b.2)));
                ranks[r] = scored.into_iter().map(|(u, _, _)| u).collect();
                for (p, &u) in ranks[r].iter().enumerate() {
                    pos_in_rank[u] = p;
                }
            }
        }
        // Keep cluster members contiguous inside each rank and consistently ordered
        // across ranks so cluster containers never interleave or cross in 2D.
        if !model.clusters.is_empty() {
            let mut cluster_pos_sum = vec![0.0_f32; model.clusters.len()];
            let mut cluster_pos_cnt = vec![0usize; model.clusters.len()];
            for layer in &ranks {
                let denom = layer.len().max(1) as f32;
                for (p, &u) in layer.iter().enumerate() {
                    if let Some(cid) = model.nodes[u].cluster {
                        cluster_pos_sum[cid] += (p as f32 + 0.5_f32) / denom;
                        cluster_pos_cnt[cid] += 1;
                    }
                }
            }
            let cluster_avg: Vec<f32> = cluster_pos_sum
                .iter()
                .zip(cluster_pos_cnt.iter())
                .map(|(&s, &c)| if c > 0 { s / c as f32 } else { 0.5_f32 })
                .collect();

            for layer in &mut ranks {
                let denom = layer.len().max(1) as f32;
                let mut keyed: Vec<(usize, f32, usize, usize)> = layer
                    .iter()
                    .enumerate()
                    .map(|(p, &u)| {
                        let norm_p = (p as f32 + 0.5_f32) / denom;
                        let (key, cid_key) = match model.nodes[u].cluster {
                            Some(cid) => (cluster_avg[cid], cid),
                            None => (norm_p, usize::MAX),
                        };
                        (u, key, cid_key, p)
                    })
                    .collect();
                keyed.sort_by(|a, b| {
                    a.1.total_cmp(&b.1)
                        .then_with(|| a.2.cmp(&b.2))
                        .then_with(|| a.3.cmp(&b.3))
                });
                *layer = keyed.into_iter().map(|(u, _, _, _)| u).collect();
            }
        }
    }

    let mut node_rank_of = vec![0usize; n];
    for (ri, layer) in ranks.iter().enumerate() {
        for &u in layer {
            if u < n {
                node_rank_of[u] = ri;
            }
        }
    }

    // 4. Coordinate placement for TB or LR with generous cluster & edge breathing room.
    const CLUSTER_PAD_X: f32 = 22.0_f32;
    const CLUSTER_PAD_TOP: f32 = 34.0_f32;
    const CLUSTER_PAD_BOTTOM: f32 = 20.0_f32;
    const CLUSTER_MIN_GUTTER: f32 = 16.0_f32;

    let base_rank_gap = match dir {
        LayoutDir::TB => 84.0_f32,
        LayoutDir::LR => 88.0_f32,
    };
    let cluster_rank_gap = match dir {
        LayoutDir::TB => 102.0_f32,
        LayoutDir::LR => 106.0_f32,
    };
    let base_node_gap = 42.0_f32;
    let cluster_cross_gap = match dir {
        LayoutDir::LR => 76.0_f32, // bottom (20) + top header (34) + 22 gutter
        LayoutDir::TB => 68.0_f32, // right (22) + left (22) + 24 gutter
    };
    let gap_between = |a: usize, b: usize| -> f32 {
        let ca = model.nodes[a].cluster;
        let cb = model.nodes[b].cluster;
        if ca != cb && (ca.is_some() || cb.is_some()) {
            cluster_cross_gap
        } else {
            base_node_gap
        }
    };

    let mut rects = vec![Rect::NOTHING; n];
    let mut primary_cursor = 0.0_f32;
    for (ri, layer) in ranks.iter().enumerate() {
        if layer.is_empty() {
            continue;
        }
        let layer_depth = layer
            .iter()
            .map(|&u| match dir {
                LayoutDir::TB => node_sizes[u].y,
                LayoutDir::LR => node_sizes[u].x,
            })
            .fold(0.0_f32, f32::max);
        let mut total_cross: f32 = layer
            .iter()
            .map(|&u| match dir {
                LayoutDir::TB => node_sizes[u].x,
                LayoutDir::LR => node_sizes[u].y,
            })
            .sum();
        for k in 1..layer.len() {
            total_cross += gap_between(layer[k - 1], layer[k]);
        }
        let mut cross_cursor = -total_cross * 0.5_f32;
        for (li, &u) in layer.iter().enumerate() {
            if li > 0 {
                cross_cursor += gap_between(layer[li - 1], u);
            }
            let sz = node_sizes[u];
            let center = match dir {
                LayoutDir::TB => egui::pos2(
                    cross_cursor + sz.x * 0.5_f32,
                    primary_cursor + layer_depth * 0.5_f32,
                ),
                LayoutDir::LR => egui::pos2(
                    primary_cursor + layer_depth * 0.5_f32,
                    cross_cursor + sz.y * 0.5_f32,
                ),
            };
            rects[u] = Rect::from_center_size(center, sz);
            cross_cursor += match dir {
                LayoutDir::TB => sz.x,
                LayoutDir::LR => sz.y,
            };
        }

        let crosses_cluster_boundary = !model.clusters.is_empty() && {
            let cur_has = layer.iter().any(|&u| model.nodes[u].cluster.is_some());
            let next_opt = ranks.get(ri + 1);
            let next_has = next_opt
                .is_some_and(|next| next.iter().any(|&u| model.nodes[u].cluster.is_some()));
            let share_any = next_opt.is_some_and(|next| {
                layer.iter().any(|&u| {
                    model.nodes[u]
                        .cluster
                        .is_some_and(|cu| next.iter().any(|&v| model.nodes[v].cluster == Some(cu)))
                })
            });
            (cur_has || next_has) && !share_any
        };
        primary_cursor += layer_depth
            + if crosses_cluster_boundary {
                cluster_rank_gap
            } else {
                base_rank_gap
            };
    }

    // 5. Cluster bounding boxes + guaranteed non-overlap separation pass.
    let cluster_rect_of = |cid: usize, node_rects: &[Rect]| -> Option<Rect> {
        let mut b = Rect::NOTHING;
        for &m in &model.clusters[cid].members {
            if m < node_rects.len() {
                b = b.union(node_rects[m]);
            }
        }
        b.is_positive().then(|| {
            Rect::from_min_max(
                egui::pos2(b.left() - CLUSTER_PAD_X, b.top() - CLUSTER_PAD_TOP),
                egui::pos2(b.right() + CLUSTER_PAD_X, b.bottom() + CLUSTER_PAD_BOTTOM),
            )
        })
    };

    if model.clusters.len() >= 2 {
        let mut cluster_order: Vec<(usize, f32)> = (0..model.clusters.len())
            .filter_map(|cid| {
                cluster_rect_of(cid, &rects).map(|r| {
                    let cross_center = match dir {
                        LayoutDir::LR => r.center().y,
                        LayoutDir::TB => r.center().x,
                    };
                    (cid, cross_center)
                })
            })
            .collect();
        cluster_order.sort_by(|a, b| a.1.total_cmp(&b.1).then_with(|| a.0.cmp(&b.0)));

        for _pass in 0..2 {
            for i in 0..cluster_order.len() {
                let ca = cluster_order[i].0;
                for j in (i + 1)..cluster_order.len() {
                    let cb = cluster_order[j].0;
                    let (Some(ra), Some(rb)) =
                        (cluster_rect_of(ca, &rects), cluster_rect_of(cb, &rects))
                    else {
                        continue;
                    };
                    let delta = match dir {
                        LayoutDir::LR => {
                            let primary_overlap = ra.left() < rb.right() + CLUSTER_MIN_GUTTER
                                && rb.left() < ra.right() + CLUSTER_MIN_GUTTER;
                            let cross_overlap = rb.top() < ra.bottom() + CLUSTER_MIN_GUTTER
                                && ra.top() < rb.bottom() + CLUSTER_MIN_GUTTER;
                            if primary_overlap && cross_overlap {
                                let shift = (ra.bottom() + CLUSTER_MIN_GUTTER) - rb.top();
                                (shift > 0.0_f32).then_some(egui::vec2(0.0_f32, shift))
                            } else {
                                None
                            }
                        }
                        LayoutDir::TB => {
                            let primary_overlap = ra.top() < rb.bottom() + CLUSTER_MIN_GUTTER
                                && rb.top() < ra.bottom() + CLUSTER_MIN_GUTTER;
                            let cross_overlap = rb.left() < ra.right() + CLUSTER_MIN_GUTTER
                                && ra.left() < rb.right() + CLUSTER_MIN_GUTTER;
                            if primary_overlap && cross_overlap {
                                let shift = (ra.right() + CLUSTER_MIN_GUTTER) - rb.left();
                                (shift > 0.0_f32).then_some(egui::vec2(shift, 0.0_f32))
                            } else {
                                None
                            }
                        }
                    };
                    if let Some(dvec) = delta {
                        let mut to_shift = vec![false; n];
                        for &m in &model.clusters[cb].members {
                            if m < n {
                                to_shift[m] = true;
                            }
                        }
                        for layer in &ranks {
                            if let Some(first_idx) = layer.iter().position(|&u| to_shift[u]) {
                                for &u in &layer[first_idx..] {
                                    if model.nodes[u].cluster != Some(ca) {
                                        to_shift[u] = true;
                                    }
                                }
                            }
                        }
                        for (u, shifted) in to_shift.into_iter().enumerate() {
                            if shifted {
                                let r = rects[u];
                                rects[u] = Rect::from_min_max(r.min + dvec, r.max + dvec);
                            }
                        }
                    }
                }
            }
        }
    }

    let placed_nodes: Vec<PlacedNode> = (0..n)
        .map(|i| PlacedNode {
            rect: rects[i],
            lines: node_lines[i].clone(),
        })
        .collect();

    let mut placed_clusters = Vec::new();
    for ci in 0..model.clusters.len() {
        if let Some(padded) = cluster_rect_of(ci, &rects) {
            placed_clusters.push(PlacedCluster {
                cluster_idx: ci,
                rect: padded,
            });
        }
    }

    // 6. Edge curve routing (sampled cubic Beziers for clean solid/dashed/thick rendering).
    // Bypass edges skipping intermediate ranks (`rank_diff > 1`) arc cleanly outside
    // intermediate nodes in alternating lanes so curves and labels are never occluded.
    let mut pair_counts: HashMap<(usize, usize), usize> = HashMap::new();
    let mut pair_seen: HashMap<(usize, usize), usize> = HashMap::new();
    for e in &model.edges {
        let key = (e.from.min(e.to), e.from.max(e.to));
        *pair_counts.entry(key).or_insert(0) += 1;
    }

    let mut bypass_count = 0usize;
    let mut pos_lane_count = 0usize;
    let mut neg_lane_count = 0usize;
    let mut placed_edges = Vec::with_capacity(model.edges.len());
    for (ei, e) in model.edges.iter().enumerate() {
        if e.from >= n || e.to >= n {
            continue;
        }
        let r_from = rects[e.from];
        let r_to = rects[e.to];
        let rank_from = node_rank_of[e.from];
        let rank_to = node_rank_of[e.to];
        let rank_diff = rank_from.abs_diff(rank_to);
        let key = (e.from.min(e.to), e.from.max(e.to));
        let total_parallel = *pair_counts.get(&key).unwrap_or(&1);
        let slot = *pair_seen.entry(key).and_modify(|v| *v += 1).or_insert(0);
        let parallel_offset = if total_parallel > 1 {
            (slot as f32 - (total_parallel - 1) as f32 * 0.5_f32) * 24.0_f32
        } else {
            0.0_f32
        };

        let mut inter_bounds = Rect::NOTHING;
        if rank_diff > 1 {
            let min_r = rank_from.min(rank_to);
            let max_r = rank_from.max(rank_to);
            for r in (min_r + 1)..max_r {
                if let Some(layer) = ranks.get(r) {
                    for &u in layer {
                        if u < n {
                            inter_bounds = inter_bounds.union(rects[u]);
                        }
                    }
                }
            }
        }
        let hits_intermediate = |c0: Pos2, c1: Pos2, c2: Pos2, c3: Pos2| -> bool {
            if rank_diff <= 1 {
                return false;
            }
            let min_r = rank_from.min(rank_to);
            let max_r = rank_from.max(rank_to);
            for s in 1..20usize {
                let t = s as f32 / 20.0_f32;
                let pt = eval_cubic(c0, c1, c2, c3, t);
                for r in (min_r + 1)..max_r {
                    if let Some(layer) = ranks.get(r) {
                        for &u in layer {
                            if u < n && rects[u].expand(10.0_f32).contains(pt) {
                                return true;
                            }
                        }
                    }
                }
            }
            false
        };

        let (p0, p1, p2, p3) = if e.from == e.to {
            // Self-loop curving cleanly out the right side.
            let loop_w = 48.0_f32 + parallel_offset.abs();
            let a = egui::pos2(r_from.right(), r_from.center().y - r_from.height() * 0.22_f32);
            let b = egui::pos2(r_from.right(), r_from.center().y + r_from.height() * 0.22_f32);
            (
                a,
                a + egui::vec2(loop_w, -26.0_f32),
                b + egui::vec2(loop_w, 26.0_f32),
                b,
            )
        } else {
            match dir {
                LayoutDir::TB => {
                    let forward = r_to.center().y >= r_from.center().y - 2.0_f32;
                    if forward && rank_diff > 1 {
                        // Forward bypass spanning intermediate ranks: curve cleanly around
                        // intermediate nodes in alternating right/left lanes.
                        let side = if bypass_count % 2 == 0 {
                            1.0_f32
                        } else {
                            -1.0_f32
                        };
                        bypass_count += 1;
                        let lane_idx = if side > 0.0_f32 {
                            let idx = pos_lane_count;
                            pos_lane_count += 1;
                            idx
                        } else {
                            let idx = neg_lane_count;
                            neg_lane_count += 1;
                            idx
                        };
                        let clearance = 38.0_f32
                            + ((rank_diff - 1) as f32 * 16.0_f32).min(64.0_f32)
                            + lane_idx as f32 * 26.0_f32
                            + parallel_offset.abs();
                        let (start, end, apex_x) = if side > 0.0_f32 {
                            let s = egui::pos2(r_from.right(), r_from.center().y);
                            let t = egui::pos2(r_to.right(), r_to.center().y);
                            let edge_x = if inter_bounds.is_positive() {
                                inter_bounds.right().max(s.x).max(t.x)
                            } else {
                                s.x.max(t.x)
                            };
                            (s, t, edge_x + clearance)
                        } else {
                            let s = egui::pos2(r_from.left(), r_from.center().y);
                            let t = egui::pos2(r_to.left(), r_to.center().y);
                            let edge_x = if inter_bounds.is_positive() {
                                inter_bounds.left().min(s.x).min(t.x)
                            } else {
                                s.x.min(t.x)
                            };
                            (s, t, edge_x - clearance)
                        };
                        let avg_x = (start.x + end.x) * 0.5_f32;
                        let mut ctrl_x = avg_x + (apex_x - avg_x) / 0.75_f32;
                        for _ in 0..4 {
                            let c1 = egui::pos2(ctrl_x, start.y);
                            let c2 = egui::pos2(ctrl_x, end.y);
                            if !hits_intermediate(start, c1, c2, end) {
                                break;
                            }
                            ctrl_x += side * 28.0_f32;
                        }
                        (
                            start,
                            egui::pos2(ctrl_x, start.y),
                            egui::pos2(ctrl_x, end.y),
                            end,
                        )
                    } else if forward {
                        let start = egui::pos2(r_from.center().x, r_from.bottom());
                        let end = egui::pos2(r_to.center().x, r_to.top());
                        let dy = ((end.y - start.y).abs() * 0.48_f32).clamp(24.0_f32, 95.0_f32);
                        (
                            start,
                            egui::pos2(start.x + parallel_offset, start.y + dy),
                            egui::pos2(end.x + parallel_offset, end.y - dy),
                            end,
                        )
                    } else {
                        // Back-edge curves gracefully along the right side, clearing intermediate ranks.
                        let lane_idx = pos_lane_count;
                        pos_lane_count += 1;
                        let clearance = 38.0_f32
                            + (rank_diff.saturating_sub(1) as f32 * 14.0_f32).min(56.0_f32)
                            + lane_idx as f32 * 24.0_f32
                            + parallel_offset.abs();
                        let start = egui::pos2(r_from.right(), r_from.center().y);
                        let end = egui::pos2(r_to.right(), r_to.center().y);
                        let edge_x = if inter_bounds.is_positive() {
                            inter_bounds.right().max(start.x).max(end.x)
                        } else {
                            start.x.max(end.x)
                        };
                        let apex_x = edge_x + clearance;
                        let avg_x = (start.x + end.x) * 0.5_f32;
                        let mut ctrl_x = avg_x + (apex_x - avg_x) / 0.75_f32;
                        for _ in 0..4 {
                            let c1 = egui::pos2(ctrl_x, start.y);
                            let c2 = egui::pos2(ctrl_x, end.y);
                            if !hits_intermediate(start, c1, c2, end) {
                                break;
                            }
                            ctrl_x += 28.0_f32;
                        }
                        (
                            start,
                            egui::pos2(ctrl_x, start.y),
                            egui::pos2(ctrl_x, end.y),
                            end,
                        )
                    }
                }
                LayoutDir::LR => {
                    let forward = r_to.center().x >= r_from.center().x - 2.0_f32;
                    if forward && rank_diff > 1 {
                        // Forward bypass spanning intermediate columns: arc cleanly below/above
                        // intermediate nodes in alternating vertical lanes.
                        let side = if bypass_count % 2 == 0 {
                            1.0_f32
                        } else {
                            -1.0_f32
                        };
                        bypass_count += 1;
                        let lane_idx = if side > 0.0_f32 {
                            let idx = pos_lane_count;
                            pos_lane_count += 1;
                            idx
                        } else {
                            let idx = neg_lane_count;
                            neg_lane_count += 1;
                            idx
                        };
                        let clearance = 34.0_f32
                            + ((rank_diff - 1) as f32 * 14.0_f32).min(56.0_f32)
                            + lane_idx as f32 * 24.0_f32
                            + parallel_offset.abs();
                        let (start, end, apex_y) = if side > 0.0_f32 {
                            let s = egui::pos2(r_from.center().x, r_from.bottom());
                            let t = egui::pos2(r_to.center().x, r_to.bottom());
                            let edge_y = if inter_bounds.is_positive() {
                                inter_bounds.bottom().max(s.y).max(t.y)
                            } else {
                                s.y.max(t.y)
                            };
                            (s, t, edge_y + clearance)
                        } else {
                            let s = egui::pos2(r_from.center().x, r_from.top());
                            let t = egui::pos2(r_to.center().x, r_to.top());
                            let edge_y = if inter_bounds.is_positive() {
                                inter_bounds.top().min(s.y).min(t.y)
                            } else {
                                s.y.min(t.y)
                            };
                            (s, t, edge_y - clearance)
                        };
                        let avg_y = (start.y + end.y) * 0.5_f32;
                        let mut ctrl_y = avg_y + (apex_y - avg_y) / 0.75_f32;
                        for _ in 0..4 {
                            let c1 = egui::pos2(start.x, ctrl_y);
                            let c2 = egui::pos2(end.x, ctrl_y);
                            if !hits_intermediate(start, c1, c2, end) {
                                break;
                            }
                            ctrl_y += side * 26.0_f32;
                        }
                        (
                            start,
                            egui::pos2(start.x, ctrl_y),
                            egui::pos2(end.x, ctrl_y),
                            end,
                        )
                    } else if forward {
                        let start = egui::pos2(r_from.right(), r_from.center().y);
                        let end = egui::pos2(r_to.left(), r_to.center().y);
                        let dx = ((end.x - start.x).abs() * 0.48_f32).clamp(24.0_f32, 95.0_f32);
                        (
                            start,
                            egui::pos2(start.x + dx, start.y + parallel_offset),
                            egui::pos2(end.x - dx, end.y + parallel_offset),
                            end,
                        )
                    } else {
                        let lane_idx = pos_lane_count;
                        pos_lane_count += 1;
                        let clearance = 36.0_f32
                            + (rank_diff.saturating_sub(1) as f32 * 14.0_f32).min(56.0_f32)
                            + lane_idx as f32 * 24.0_f32
                            + parallel_offset.abs();
                        let start = egui::pos2(r_from.center().x, r_from.bottom());
                        let end = egui::pos2(r_to.center().x, r_to.bottom());
                        let edge_y = if inter_bounds.is_positive() {
                            inter_bounds.bottom().max(start.y).max(end.y)
                        } else {
                            start.y.max(end.y)
                        };
                        let apex_y = edge_y + clearance;
                        let avg_y = (start.y + end.y) * 0.5_f32;
                        let mut ctrl_y = avg_y + (apex_y - avg_y) / 0.75_f32;
                        for _ in 0..4 {
                            let c1 = egui::pos2(start.x, ctrl_y);
                            let c2 = egui::pos2(end.x, ctrl_y);
                            if !hits_intermediate(start, c1, c2, end) {
                                break;
                            }
                            ctrl_y += 26.0_f32;
                        }
                        (
                            start,
                            egui::pos2(start.x, ctrl_y),
                            egui::pos2(end.x, ctrl_y),
                            end,
                        )
                    }
                }
            }
        };

        let samples = 20usize;
        let mut pts = Vec::with_capacity(samples + 1);
        for s in 0..=samples {
            let t = s as f32 / samples as f32;
            pts.push(eval_cubic(p0, p1, p2, p3, t));
        }
        let label_pos = eval_cubic(p0, p1, p2, p3, 0.5_f32);
        let arrow_dir = (pts[samples] - pts[samples - 1]).normalized();
        let start_dir = (pts[0] - pts[1]).normalized();
        placed_edges.push(PlacedEdge {
            edge_idx: ei,
            points: pts,
            label_pos,
            arrow_tip: p3,
            arrow_dir,
            start_tip: p0,
            start_dir,
        });
    }

    let mut bounds = Rect::NOTHING;
    for pn in &placed_nodes {
        bounds = bounds.union(pn.rect);
    }
    for pc in &placed_clusters {
        bounds = bounds.union(pc.rect);
    }
    for pe in &placed_edges {
        for &pt in &pe.points {
            bounds.extend_with(pt);
        }
    }
    if !bounds.is_positive() {
        bounds = Rect::from_center_size(Pos2::ZERO, egui::vec2(200.0_f32, 120.0_f32));
    }
    bounds = bounds.expand(44.0_f32);

    GraphLayout {
        nodes: placed_nodes,
        clusters: placed_clusters,
        edges: placed_edges,
        bounds,
    }
}

fn eval_cubic(p0: Pos2, p1: Pos2, p2: Pos2, p3: Pos2, t: f32) -> Pos2 {
    let u = 1.0_f32 - t;
    let uu = u * u;
    let tt = t * t;
    let uuu = uu * u;
    let ttt = tt * t;
    egui::pos2(
        uuu * p0.x + 3.0_f32 * uu * t * p1.x + 3.0_f32 * u * tt * p2.x + ttt * p3.x,
        uuu * p0.y + 3.0_f32 * uu * t * p1.y + 3.0_f32 * u * tt * p2.y + ttt * p3.y,
    )
}

fn compute_sequence_layout(seq: &SequenceModel) -> SeqLayout {
    let count = seq.participants.len().max(1);
    let pitch = 176.0_f32;
    let box_h = 38.0_f32;
    let mut participant_x = Vec::with_capacity(count);
    let mut header_rects = Vec::with_capacity(count);

    for (i, part) in seq.participants.iter().enumerate() {
        let cx = i as f32 * pitch;
        participant_x.push(cx);
        let w = (part.label.chars().count() as f32 * 7.8_f32 + 32.0_f32).clamp(96.0_f32, 158.0_f32);
        header_rects.push(Rect::from_center_size(
            egui::pos2(cx, box_h * 0.5_f32),
            egui::vec2(w, box_h),
        ));
    }

    let lifeline_top = box_h;
    let row_step = 48.0_f32;
    let first_row_y = lifeline_top + 42.0_f32;
    let mut row_y = Vec::with_capacity(seq.messages.len());
    for i in 0..seq.messages.len() {
        row_y.push(first_row_y + i as f32 * row_step);
    }
    let lifeline_bottom = if let Some(&last_y) = row_y.last() {
        last_y + 48.0_f32
    } else {
        lifeline_top + 120.0_f32
    };

    let footer_rects: Vec<Rect> = header_rects
        .iter()
        .map(|hr| {
            Rect::from_center_size(
                egui::pos2(hr.center().x, lifeline_bottom + box_h * 0.5_f32),
                hr.size(),
            )
        })
        .collect();

    let mut bounds = Rect::NOTHING;
    for r in header_rects.iter().chain(footer_rects.iter()) {
        bounds = bounds.union(*r);
    }
    if !bounds.is_positive() {
        bounds = Rect::from_min_size(Pos2::ZERO, egui::vec2(300.0_f32, 200.0_f32));
    }
    bounds = bounds.expand(52.0_f32);

    SeqLayout {
        participant_x,
        header_rects,
        footer_rects,
        lifeline_top,
        lifeline_bottom,
        row_y,
        bounds,
    }
}

// ---------------------------------------------------------------------------
// Interactive Diagram View & Renderer Registration
// ---------------------------------------------------------------------------

struct DiagramRenderer {
    desc: RendererDescriptor,
}

impl DiagramRenderer {
    fn new() -> Self {
        Self {
            desc: RendererDescriptor::builtin(
                "builtin.diagram",
                "Diagram",
                RendererGroup::Visual,
                90,
                Some(MAX_DIAGRAM_BYTES),
                true,
                "Pure-Rust interactive Graphviz DOT & Mermaid diagram renderer",
            ),
        }
    }
}

impl FileRenderer for DiagramRenderer {
    fn descriptor(&self) -> &RendererDescriptor {
        &self.desc
    }

    fn score(&self, probe: &FileProbe, _profile: RenderProfile) -> Option<i16> {
        let ext = probe.ext.as_str();
        let fmt = probe.format_id.as_str();
        if matches!(ext, "dot" | "gv" | "mmd" | "mermaid")
            || matches!(fmt, "dot" | "gv" | "graphviz" | "mmd" | "mermaid")
        {
            return Some(90);
        }
        let mime = probe.declared_mime.to_ascii_lowercase();
        if mime.contains("graphviz") || mime.contains("mermaid") {
            return Some(88);
        }
        None
    }

    fn render(&self, input: &RenderInput) -> Result<Box<dyn RenderedView>, String> {
        let (source, _truncated) = input.read_text_capped(MAX_DIAGRAM_BYTES)?;
        let (flavor, model) = parse_diagram(&source, &input.probe.ext)?;

        let (dir, graph_layout, seq_layout) = match &model {
            DiagramModel::Graph(g) => {
                let mut d = g.default_dir;
                let mut lay = compute_graph_layout(g, d);
                // Pre-check ultra-wide LR graphs so even the first rendered frame
                // opens in a cleaner TB orientation when LR would crush below ~46%.
                if d == LayoutDir::LR {
                    let lr_bounds = lay.bounds;
                    let lr_aspect = lr_bounds.width() / lr_bounds.height().max(1.0_f32);
                    if lr_aspect > 2.4_f32 {
                        let ref_view =
                            Rect::from_min_size(Pos2::ZERO, egui::vec2(900.0_f32, 580.0_f32));
                        let lr_est = compute_fit_scale(ref_view, lr_bounds);
                        if lr_est < 0.46_f32 {
                            let tb_lay = compute_graph_layout(g, LayoutDir::TB);
                            let tb_est = compute_fit_scale(ref_view, tb_lay.bounds);
                            if tb_est > lr_est * 1.18_f32 {
                                d = LayoutDir::TB;
                                lay = tb_lay;
                            }
                        }
                    }
                }
                (d, Some(lay), None)
            }
            DiagramModel::Sequence(s) => (LayoutDir::TB, None, Some(compute_sequence_layout(s))),
        };

        Ok(Box::new(DiagramView {
            flavor,
            model,
            source,
            dir,
            graph_layout,
            seq_layout,
            fit_mode: true,
            auto_orient_checked: false,
            zoom: 1.0,
            pan: Vec2::ZERO,
            selected: None,
            search_query: String::new(),
            search_query_lower: String::new(),
            cached_search_hits: Vec::new(),
            active_search_cursor: 0,
            prev_hud_rect: None,
        }))
    }
}

struct DiagramView {
    flavor: DiagramFlavor,
    model: DiagramModel,
    source: String,
    dir: LayoutDir,
    graph_layout: Option<GraphLayout>,
    seq_layout: Option<SeqLayout>,
    fit_mode: bool,
    auto_orient_checked: bool,
    zoom: f32,
    pan: Vec2,
    selected: Option<usize>,
    search_query: String,
    search_query_lower: String,
    cached_search_hits: Vec<usize>,
    active_search_cursor: usize,
    prev_hud_rect: Option<Rect>,
}

impl DiagramView {
    fn set_dir(&mut self, dir: LayoutDir) {
        self.auto_orient_checked = true;
        if self.dir == dir {
            return;
        }
        self.dir = dir;
        if let DiagramModel::Graph(g) = &self.model {
            self.graph_layout = Some(compute_graph_layout(g, dir));
            self.fit_mode = true;
            self.pan = Vec2::ZERO;
        }
    }

    fn diagram_bounds(&self) -> Rect {
        if let Some(gl) = &self.graph_layout {
            gl.bounds
        } else if let Some(sl) = &self.seq_layout {
            sl.bounds
        } else {
            Rect::from_center_size(Pos2::ZERO, egui::vec2(300.0_f32, 200.0_f32))
        }
    }

    fn set_search_query(&mut self, query: String) {
        if self.search_query == query {
            return;
        }
        self.search_query = query;
        self.search_query_lower = self.search_query.trim().to_ascii_lowercase();
        self.cached_search_hits.clear();
        self.active_search_cursor = 0;
        if self.search_query_lower.is_empty() {
            return;
        }
        let q = self.search_query_lower.as_str();
        match &self.model {
            DiagramModel::Graph(g) => {
                for (idx, n) in g.nodes.iter().enumerate() {
                    if n.label.to_ascii_lowercase().contains(q)
                        || n.id.to_ascii_lowercase().contains(q)
                    {
                        self.cached_search_hits.push(idx);
                    }
                }
            }
            DiagramModel::Sequence(s) => {
                for (idx, p) in s.participants.iter().enumerate() {
                    if p.label.to_ascii_lowercase().contains(q)
                        || p.id.to_ascii_lowercase().contains(q)
                    {
                        self.cached_search_hits.push(idx);
                    }
                }
            }
        }
    }

    fn node_matches_search(&self, idx: usize) -> bool {
        !self.cached_search_hits.is_empty() && self.cached_search_hits.binary_search(&idx).is_ok()
    }
}

impl RenderedView for DiagramView {
    fn renderer_id(&self) -> &str {
        "builtin.diagram"
    }

    fn label(&self) -> &str {
        "Diagram"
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
            ViewCommand::ResetZoom => {
                self.fit_mode = true;
                self.zoom = 1.0;
                self.pan = Vec2::ZERO;
            }
            ViewCommand::Copy => {
                ctx.copy_text(self.source.clone());
            }
            ViewCommand::Find(query) => {
                self.set_search_query(query);
            }
            ViewCommand::ToggleWrap => {}
        }
    }

    fn find_next(&mut self) {
        if self.cached_search_hits.is_empty() {
            return;
        }
        self.active_search_cursor = (self.active_search_cursor + 1) % self.cached_search_hits.len();
        self.selected = Some(self.cached_search_hits[self.active_search_cursor]);
    }

    fn find_prev(&mut self) {
        if self.cached_search_hits.is_empty() {
            return;
        }
        self.active_search_cursor = if self.active_search_cursor == 0 {
            self.cached_search_hits.len() - 1
        } else {
            self.active_search_cursor - 1
        };
        self.selected = Some(self.cached_search_hits[self.active_search_cursor]);
    }

    fn find_status(&self) -> Option<(usize, usize)> {
        if self.search_query_lower.is_empty() {
            return None;
        }
        let total = self.cached_search_hits.len();
        if total == 0 {
            Some((0, 0))
        } else {
            Some((self.active_search_cursor.min(total - 1) + 1, total))
        }
    }

    fn metadata_chips(&self) -> Vec<MetadataChip> {
        let mut chips = vec![MetadataChip::tinted(self.flavor.chip_label(), theme::BLUE)];
        match &self.model {
            DiagramModel::Graph(g) => {
                chips.push(MetadataChip::plain(format!("{} nodes", g.nodes.len())));
                chips.push(MetadataChip::plain(format!("{} edges", g.edges.len())));
                if !g.clusters.is_empty() {
                    chips.push(MetadataChip::plain(format!("{} groups", g.clusters.len())));
                }
            }
            DiagramModel::Sequence(s) => {
                chips.push(MetadataChip::plain(format!(
                    "{} participants",
                    s.participants.len()
                )));
                chips.push(MetadataChip::plain(format!("{} messages", s.messages.len())));
            }
        }
        chips
    }

    fn ui(&mut self, ui: &mut Ui, _actions: &mut Vec<ShellAction>) {
        let dark = ui.visuals().dark_mode;
        let p = theme::palette(ui);
        let is_graph = matches!(self.model, DiagramModel::Graph(_));

        // Edge-to-edge Interactive Diagram Canvas (0px top chrome).
        let (rect, mut response) = ui.allocate_exact_size(
            ui.available_size().max(egui::vec2(120.0_f32, 120.0_f32)),
            Sense::click_and_drag(),
        );

        let safe = super::shell::hud_safe_zones(ui.ctx());

        // Compute floating inspector card rect up front so canvas hit-testing excludes it
        // (offsets cleanly below ViewerShell's top-right Find overlay when open).
        let inspector_card_rect = self.selected.map(|_| {
            let top_y = rect.top() + 10.0_f32 + safe.top_right_inset;
            let cw = 264.0_f32.min((rect.width() - 24.0_f32).max(160.0_f32));
            let avail_h = (rect.bottom() - top_y - 46.0_f32).max(100.0_f32);
            let ch = 268.0_f32.min(avail_h);
            Rect::from_min_size(
                egui::pos2(rect.right() - cw - 10.0_f32, top_y),
                egui::vec2(cw, ch),
            )
        });

        let pointer_pos = ui.input(|i| i.pointer.hover_pos());
        let press_origin = ui.input(|i| i.pointer.press_origin());
        let interact_pos = response.interact_pointer_pos();
        let popup_open = egui::Popup::is_any_open(ui.ctx());
        let in_overlay = |pos: Pos2| {
            self.prev_hud_rect.is_some_and(|r| r.contains(pos))
                || inspector_card_rect.is_some_and(|cr| cr.contains(pos))
        };
        let pointer_over_overlay = popup_open || pointer_pos.is_some_and(in_overlay);
        let press_in_overlay = popup_open
            || press_origin.is_some_and(in_overlay)
            || interact_pos.is_some_and(in_overlay);

        if response.dragged() && !press_in_overlay {
            response = response.on_hover_cursor(CursorIcon::Grabbing);
        }

        // On first pass with real viewport dimensions, auto-switch ultra-wide LR graphs
        // to TB if LR auto-fit would crush below 46% and TB yields a clearly larger zoom.
        let mut needs_hud_sync = false;
        if self.fit_mode && !self.auto_orient_checked && self.dir == LayoutDir::LR {
            self.auto_orient_checked = true;
            let next_tb_layout =
                if let (DiagramModel::Graph(g), Some(gl)) = (&self.model, &self.graph_layout) {
                    let lr_bounds = gl.bounds;
                    let lr_aspect = lr_bounds.width() / lr_bounds.height().max(1.0_f32);
                    let lr_fit = compute_fit_scale(rect, lr_bounds);
                    if lr_fit < 0.46_f32 && lr_aspect > 2.4_f32 {
                        let tb_layout = compute_graph_layout(g, LayoutDir::TB);
                        let tb_fit = compute_fit_scale(rect, tb_layout.bounds);
                        (tb_fit > lr_fit * 1.18_f32).then_some(tb_layout)
                    } else {
                        None
                    }
                } else {
                    None
                };
            if let Some(tb_layout) = next_tb_layout {
                self.dir = LayoutDir::TB;
                self.graph_layout = Some(tb_layout);
                needs_hud_sync = true;
            }
        }

        let prev_zoom = self.zoom;
        let bounds = self.diagram_bounds();
        let fit_scale = compute_fit_scale(rect, bounds);

        let mut scale = if self.fit_mode {
            fit_scale
        } else {
            self.zoom.clamp(MIN_ZOOM, MAX_ZOOM)
        };

        // Drag pan (excluded over HUD and inspector card).
        if response.dragged() && !press_in_overlay {
            self.fit_mode = false;
            self.pan += ui.input(|i| i.pointer.delta());
        }

        // Pointer-anchored scroll & Ctrl+scroll zoom (excluded over HUD and inspector card).
        if response.hovered() && !pointer_over_overlay {
            let (zoom_delta, scroll_y) = ui.input(|i| (i.zoom_delta(), i.smooth_scroll_delta.y));
            let factor = if (zoom_delta - 1.0_f32).abs() > 1e-4_f32 {
                zoom_delta
            } else if scroll_y.abs() > 0.01_f32 {
                (scroll_y * 0.0028_f32).exp()
            } else {
                1.0_f32
            };
            if (factor - 1.0_f32).abs() > 1e-4_f32 {
                let prev = scale;
                let next = (prev * factor).clamp(MIN_ZOOM, MAX_ZOOM);
                if let Some(cursor) = response.hover_pos() {
                    let anchor = cursor - rect.center();
                    let ratio = next / prev.max(1e-4_f32);
                    self.pan = anchor * (1.0_f32 - ratio) + self.pan * ratio;
                }
                self.fit_mode = false;
                scale = next;
            }
        }

        if response.double_clicked() && !press_in_overlay && !pointer_over_overlay {
            self.fit_mode = true;
            scale = fit_scale;
            self.pan = Vec2::ZERO;
        }

        // Clamp pan gently around diagram bounds
        let max_pan_x = (bounds.width() * scale * 0.65_f32 + rect.width() * 0.35_f32).max(80.0_f32);
        let max_pan_y =
            (bounds.height() * scale * 0.65_f32 + rect.height() * 0.35_f32).max(80.0_f32);
        self.pan.x = self.pan.x.clamp(-max_pan_x, max_pan_x);
        self.pan.y = self.pan.y.clamp(-max_pan_y, max_pan_y);
        self.zoom = scale;
        if needs_hud_sync || (self.zoom - prev_zoom).abs() > 0.005_f32 {
            ui.ctx().request_repaint();
        }

        let world_center = bounds.center();
        let screen_center = rect.center() + self.pan;
        let to_screen = |pt: Pos2| -> Pos2 { screen_center + (pt - world_center) * scale };
        let rect_to_screen = |r: Rect| -> Rect { Rect::from_min_max(to_screen(r.min), to_screen(r.max)) };

        // Paint canvas background + subtle calibration dot grid
        let painter = ui.painter().with_clip_rect(rect);
        painter.rect_filled(rect, 7, p.plinth);
        paint_dot_grid(&painter, rect, screen_center, (28.0_f32 * scale).clamp(14.0_f32, 48.0_f32), p);

        // Compute hovered node and handle click selection (excluding HUD and inspector card).
        let hover_pos = if pointer_over_overlay {
            None
        } else {
            response.hover_pos().filter(|pos| !in_overlay(*pos))
        };

        let hovered_node = hover_pos.and_then(|pos| match &self.model {
            DiagramModel::Graph(_) => self.graph_layout.as_ref().and_then(|gl| {
                gl.nodes
                    .iter()
                    .enumerate()
                    .find(|(_, pn)| rect_to_screen(pn.rect).contains(pos))
                    .map(|(i, _)| i)
            }),
            DiagramModel::Sequence(_) => self.seq_layout.as_ref().and_then(|sl| {
                sl.header_rects
                    .iter()
                    .enumerate()
                    .find(|(i, hr)| {
                        rect_to_screen(**hr).contains(pos)
                            || rect_to_screen(sl.footer_rects[*i]).contains(pos)
                    })
                    .map(|(i, _)| i)
            }),
        });
        let hovered_edge = if hovered_node.is_none() {
            hover_pos.and_then(|pos| match &self.model {
                DiagramModel::Graph(_) => self.graph_layout.as_ref().and_then(|gl| {
                    let max_dist_sq = 14.0_f32 * 14.0_f32;
                    let mut best: Option<(usize, f32)> = None;
                    for pe in &gl.edges {
                        let mut min_d2 = f32::INFINITY;
                        for seg in pe.points.windows(2) {
                            let d2 = dist_sq_point_to_segment(
                                pos,
                                to_screen(seg[0]),
                                to_screen(seg[1]),
                            );
                            if d2 < min_d2 {
                                min_d2 = d2;
                            }
                        }
                        if min_d2 <= max_dist_sq && best.is_none_or(|(_, bd)| min_d2 < bd) {
                            best = Some((pe.edge_idx, min_d2));
                        }
                    }
                    best.map(|(idx, _)| idx)
                }),
                DiagramModel::Sequence(_) => None,
            })
        } else {
            None
        };
        if hovered_node.is_some() && !response.dragged() {
            response = response.on_hover_cursor(CursorIcon::PointingHand);
        }

        if response.clicked() && !press_in_overlay {
            if let Some(click_pos) = response.interact_pointer_pos() {
                if !in_overlay(click_pos) {
                    let hit = match &self.model {
                        DiagramModel::Graph(_) => self.graph_layout.as_ref().and_then(|gl| {
                            gl.nodes
                                .iter()
                                .enumerate()
                                .find(|(_, pn)| rect_to_screen(pn.rect).contains(click_pos))
                                .map(|(i, _)| i)
                        }),
                        DiagramModel::Sequence(_) => self.seq_layout.as_ref().and_then(|sl| {
                            sl.header_rects
                                .iter()
                                .enumerate()
                                .find(|(i, hr)| {
                                    rect_to_screen(**hr).contains(click_pos)
                                        || rect_to_screen(sl.footer_rects[*i]).contains(click_pos)
                                })
                                .map(|(i, _)| i)
                        }),
                    };
                    self.selected = hit;
                }
            }
        }

        // Paint diagram content
        let focus_node = self.selected.or(hovered_node);
        match &self.model {
            DiagramModel::Graph(graph) => {
                if let Some(layout) = &self.graph_layout {
                    self.paint_graph(
                        &painter,
                        graph,
                        layout,
                        &to_screen,
                        &rect_to_screen,
                        scale,
                        focus_node,
                        hovered_node,
                        hovered_edge,
                        p,
                        dark,
                    );
                }
            }
            DiagramModel::Sequence(seq) => {
                if let Some(layout) = &self.seq_layout {
                    self.paint_sequence(
                        &painter,
                        seq,
                        layout,
                        &to_screen,
                        &rect_to_screen,
                        scale,
                        focus_node,
                        hovered_node,
                        p,
                        dark,
                    );
                }
            }
        }

        // Outer canvas frame & specular chrome
        painter.rect_stroke(rect, 7, Stroke::new(1.0_f32, p.border), StrokeKind::Inside);
        design::specimen_card_chrome(&painter, rect, 7.0_f32, None, p, dark);

        // Interactive 26px translucent floating glass HUD capsule anchored at bottom-center
        // (keeping bottom-right strictly clear for ViewerShell's info micro-pill).
        if rect.width() >= 120.0_f32 && rect.height() >= 56.0_f32 {
            let inset = 10.0_f32;
            let capsule_h = 26.0_f32;
            let est_w = if is_graph { 216.0_f32 } else { 148.0_f32 };
            let right_reserve = if safe.bottom_right_width > 0.0_f32 {
                safe.bottom_right_width + 8.0_f32
            } else {
                0.0_f32
            };
            let max_avail_w = (rect.width() - inset * 2.0_f32).max(80.0_f32);
            let prev_w = self.prev_hud_rect.map(|r| r.width());
            let target_w = prev_w.unwrap_or(est_w).min(max_avail_w);
            let right_limit =
                (rect.right() - inset - right_reserve).max(rect.left() + inset + 40.0_f32);
            let fits_bottom_row =
                rect.left() + inset + target_w <= rect.right() - inset - right_reserve + 1.0_f32;
            let ideal_left = rect.center().x - target_w * 0.5_f32;
            let (left, hud_bottom, max_right) =
                if fits_bottom_row || safe.bottom_right_height <= 0.0_f32 {
                    let l = if ideal_left + target_w <= right_limit {
                        ideal_left.max(rect.left() + inset)
                    } else {
                        (right_limit - target_w).max(rect.left() + inset)
                    };
                    (l, rect.bottom() - inset, right_limit.max(l + 40.0_f32))
                } else {
                    let full_right = rect.right() - inset;
                    let l = ideal_left.clamp(
                        rect.left() + inset,
                        (full_right - target_w).max(rect.left() + inset),
                    );
                    let lifted_bottom = (rect.bottom() - inset - safe.bottom_right_height - 6.0_f32)
                        .max(rect.top() + inset + capsule_h);
                    (l, lifted_bottom, full_right.max(l + 40.0_f32))
                };
            let hud_max = Rect::from_min_max(
                egui::pos2(left, hud_bottom - capsule_h),
                egui::pos2(max_right, hud_bottom),
            );

            let (hud_bg, hud_border, hud_text, hud_muted, hud_accent, hud_active_bg, hud_hover_bg) =
                if dark {
                    (
                        Color32::from_rgba_unmultiplied(22, 24, 28, 215),
                        Color32::from_rgba_unmultiplied(92, 96, 106, 175),
                        Color32::from_rgb(236, 234, 228),
                        Color32::from_rgb(164, 166, 172),
                        Color32::from_rgb(244, 174, 139),
                        Color32::from_rgba_unmultiplied(244, 174, 139, 36),
                        Color32::from_rgba_unmultiplied(255, 252, 246, 24),
                    )
                } else {
                    (
                        Color32::from_rgba_unmultiplied(248, 246, 240, 230),
                        Color32::from_rgba_unmultiplied(166, 162, 152, 190),
                        Color32::from_rgb(34, 35, 32),
                        Color32::from_rgb(96, 97, 90),
                        Color32::from_rgb(144, 63, 41),
                        Color32::from_rgba_unmultiplied(144, 63, 41, 28),
                        Color32::from_rgba_unmultiplied(34, 32, 28, 18),
                    )
                };

            let pct = (scale * 100.0_f32).round().max(1.0_f32) as u32;
            let is_fit = self.fit_mode && self.pan.length_sq() < 4.0_f32;
            let mut hud_changed = false;

            let hud_resp = ui.scope_builder(
                UiBuilder::new()
                    .id_salt("diagram-canvas-hud")
                    .max_rect(hud_max)
                    .layout(egui::Layout::left_to_right(egui::Align::Center)),
                |ui| {
                    ui.set_clip_rect(rect.intersect(ui.clip_rect()));
                    {
                        let w = &mut ui.visuals_mut().widgets;
                        w.hovered.weak_bg_fill = hud_hover_bg;
                        w.hovered.bg_fill = hud_hover_bg;
                        w.hovered.bg_stroke = Stroke::NONE;
                        w.active.weak_bg_fill = hud_active_bg;
                        w.active.bg_fill = hud_active_bg;
                        w.active.bg_stroke = Stroke::NONE;
                    }
                    egui::Frame::new()
                        .fill(hud_bg)
                        .stroke(Stroke::new(1.0_f32, hud_border))
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(egui::Margin::symmetric(7, 3))
                        .show(ui, |ui| {
                            ui.set_height(20.0_f32);
                            ui.spacing_mut().item_spacing = egui::vec2(2.0_f32, 0.0_f32);
                            ui.spacing_mut().button_padding = egui::vec2(5.0_f32, 1.0_f32);
                            ui.spacing_mut().interact_size = egui::vec2(18.0_f32, 20.0_f32);

                            // [ − | 100% | + | Fit ]
                            if diagram_hud_btn(ui, "−", hud_text, false, hud_active_bg, true)
                                .on_hover_text("Zoom out")
                                .clicked()
                            {
                                self.fit_mode = false;
                                self.zoom = (scale / 1.2_f32).clamp(MIN_ZOOM, MAX_ZOOM);
                                hud_changed = true;
                            }
                            let zoom_lbl = format!("{pct}%");
                            if diagram_hud_btn(
                                ui,
                                &zoom_lbl,
                                if is_fit { hud_muted } else { hud_text },
                                false,
                                hud_active_bg,
                                true,
                            )
                            .on_hover_text("Click to set 100% scale · Scroll to zoom · Click a node to inspect")
                            .clicked()
                            {
                                self.fit_mode = false;
                                self.zoom = 1.0_f32;
                                hud_changed = true;
                            }
                            if diagram_hud_btn(ui, "+", hud_text, false, hud_active_bg, true)
                                .on_hover_text("Zoom in")
                                .clicked()
                            {
                                self.fit_mode = false;
                                self.zoom = (scale * 1.2_f32).clamp(MIN_ZOOM, MAX_ZOOM);
                                hud_changed = true;
                            }
                            if diagram_hud_btn(
                                ui,
                                "Fit",
                                if is_fit { hud_accent } else { hud_text },
                                is_fit,
                                hud_active_bg,
                                false,
                            )
                            .on_hover_text("Fit entire diagram inside canvas (double-click canvas)")
                            .clicked()
                            {
                                self.fit_mode = true;
                                self.pan = Vec2::ZERO;
                                hud_changed = true;
                            }

                            // [ TB | LR ] for graph flavor
                            if is_graph {
                                diagram_hud_divider(ui, hud_border);
                                for (d, label, tip) in [
                                    (LayoutDir::TB, "TB", "Top-to-bottom layered layout"),
                                    (LayoutDir::LR, "LR", "Left-to-right layered layout"),
                                ] {
                                    let active = self.dir == d;
                                    if diagram_hud_btn(
                                        ui,
                                        label,
                                        if active { hud_accent } else { hud_muted },
                                        active,
                                        hud_active_bg,
                                        true,
                                    )
                                    .on_hover_text(tip)
                                    .clicked()
                                    {
                                        self.set_dir(d);
                                        hud_changed = true;
                                    }
                                }
                            }
                        })
                        .response
                        .rect
                },
            );

            let actual_rect = hud_resp.inner;
            let width_shifted = prev_w.is_none_or(|w| (w - actual_rect.width()).abs() > 0.5_f32);
            self.prev_hud_rect = Some(actual_rect);
            if hud_changed || width_shifted {
                ui.ctx().request_repaint();
            }
        } else {
            self.prev_hud_rect = None;
        }

        // Floating corner inspector card for the selected node/participant.
        if let (Some(sel_idx), Some(card_rect)) = (self.selected, inspector_card_rect) {
            self.show_inspector_card(ui, card_rect, sel_idx, p, dark);
        }
    }
}

impl DiagramView {
    #[allow(clippy::too_many_arguments)]
    fn paint_graph(
        &self,
        painter: &egui::Painter,
        graph: &GraphModel,
        layout: &GraphLayout,
        to_screen: &impl Fn(Pos2) -> Pos2,
        rect_to_screen: &impl Fn(Rect) -> Rect,
        scale: f32,
        focus_node: Option<usize>,
        hovered_node: Option<usize>,
        hovered_edge: Option<usize>,
        p: theme::Palette,
        dark: bool,
    ) {
        let cluster_palette = [
            Color32::from_rgb(76, 134, 186),
            Color32::from_rgb(92, 160, 126),
            Color32::from_rgb(186, 122, 82),
            Color32::from_rgb(138, 112, 182),
        ];

        let canvas_clip = painter.clip_rect();
        let node_screen_rects: Vec<Rect> = layout
            .nodes
            .iter()
            .map(|pn| rect_to_screen(pn.rect))
            .collect();

        // 1. Cluster containers
        for pc in &layout.clusters {
            let sr = rect_to_screen(pc.rect);
            let hue = cluster_palette[pc.cluster_idx % cluster_palette.len()];
            let fill = p
                .panel
                .lerp_to_gamma(hue, if dark { 0.14_f32 } else { 0.08_f32 });
            let stroke_col = hue.gamma_multiply(if dark { 0.55_f32 } else { 0.48_f32 });
            let radius = (8.0_f32 * scale).clamp(4.0_f32, 12.0_f32).round() as u8;
            painter.rect_filled(sr, CornerRadius::same(radius), fill);
            painter.rect_stroke(
                sr,
                CornerRadius::same(radius),
                Stroke::new((1.1_f32 * scale.sqrt()).clamp(0.85_f32, 1.5_f32), stroke_col),
                StrokeKind::Inside,
            );

            let pad_x = (10.0_f32 * scale).clamp(4.0_f32, 12.0_f32);
            let pad_y = (7.0_f32 * scale).clamp(2.0_f32, 9.0_f32);
            let header_band_h = (34.0_f32 * scale).min(sr.height());
            let header_clip = Rect::from_min_max(
                egui::pos2(sr.left() + 2.0_f32, sr.top() + 1.0_f32),
                egui::pos2(
                    sr.right() - 2.0_f32,
                    (sr.top() + header_band_h - 1.0_f32).min(sr.bottom() - 1.0_f32),
                ),
            )
            .intersect(canvas_clip);
            let avail_w = (sr.width() - pad_x * 2.0_f32).max(4.0_f32);
            let avail_h = (header_band_h - pad_y - 1.5_f32).max(4.0_f32);
            if header_clip.is_positive() && avail_w >= 10.0_f32 && avail_h >= 5.5_f32 {
                let title_col = p.ink_on(hue, fill);
                let mut group_font = (10.5_f32 * scale).clamp(7.0_f32, 16.0_f32);
                if group_font * 1.15_f32 > avail_h {
                    group_font = (avail_h / 1.15_f32).clamp(5.5_f32, group_font);
                }
                let galley = fit_single_line_galley(
                    painter,
                    &graph.clusters[pc.cluster_idx].label,
                    FontId::monospace(group_font),
                    title_col,
                    avail_w,
                );
                let text_y = sr.top()
                    + ((header_band_h - galley.size().y) * 0.5_f32).max(pad_y * 0.5_f32);
                let header_painter = painter.with_clip_rect(header_clip);
                header_painter.galley(egui::pos2(sr.left() + pad_x, text_y), galley, title_col);
            }
        }

        // 2. Edge curves & arrowheads
        let incoming_col = p.ink(theme::BLUE);
        let outgoing_col = p.ink(theme::ACCENT);
        let default_edge_col = p.muted.lerp_to_gamma(p.text, 0.25_f32);

        for pe in &layout.edges {
            let e = &graph.edges[pe.edge_idx];
            let is_outgoing = focus_node == Some(e.from);
            let is_incoming = focus_node == Some(e.to);
            let is_hovered_edge = hovered_edge == Some(pe.edge_idx);
            let is_related = is_outgoing || is_incoming || is_hovered_edge;
            let dimmed = focus_node.is_some() && !is_related;

            let col = if is_outgoing || is_hovered_edge {
                outgoing_col
            } else if is_incoming {
                incoming_col
            } else if dimmed {
                default_edge_col.gamma_multiply(0.32_f32)
            } else {
                default_edge_col
            };
            let base_w = match e.style {
                EdgeStyle::Thick => 2.5_f32,
                EdgeStyle::Solid | EdgeStyle::Dashed => 1.4_f32,
            };
            let width = (base_w * if is_related { 1.35_f32 } else { 1.0_f32 } * scale.sqrt())
                .clamp(0.9_f32, 4.0_f32);
            let stroke = Stroke::new(width, col);

            let screen_pts: Vec<Pos2> = pe.points.iter().map(|&pt| to_screen(pt)).collect();
            match e.style {
                EdgeStyle::Dashed => {
                    let dash = (6.0_f32 * scale).clamp(3.0_f32, 12.0_f32);
                    let gap = (4.5_f32 * scale).clamp(2.5_f32, 9.0_f32);
                    painter.extend(Shape::dashed_line(&screen_pts, stroke, dash, gap));
                }
                EdgeStyle::Solid | EdgeStyle::Thick => {
                    painter.add(Shape::line(screen_pts, stroke));
                }
            }

            let arrow_len = (9.5_f32 * scale.sqrt()).clamp(6.0_f32, 14.0_f32);
            if e.directed {
                paint_arrowhead(painter, to_screen(pe.arrow_tip), pe.arrow_dir, arrow_len, col);
            }
            if e.bidirectional {
                paint_arrowhead(painter, to_screen(pe.start_tip), pe.start_dir, arrow_len, col);
            }
        }

        // 3. Nodes
        for (ni, pn) in layout.nodes.iter().enumerate() {
            let node = &graph.nodes[ni];
            let sr = node_screen_rects[ni];
            let is_selected = self.selected == Some(ni);
            let is_hovered = hovered_node == Some(ni);
            let is_search_hit = self.node_matches_search(ni);

            let shape_tint = match node.shape {
                NodeShape::Diamond => p.amber,
                NodeShape::Circle => theme::GREEN,
                NodeShape::Stadium => theme::BLUE,
                NodeShape::Box => Color32::from_rgb(138, 126, 178),
                NodeShape::Rounded => p.accent,
            };
            let fill = if is_selected {
                p.panel.lerp_to_gamma(p.accent, if dark { 0.28_f32 } else { 0.18_f32 })
            } else if is_hovered {
                p.hover
            } else {
                p.panel
                    .lerp_to_gamma(shape_tint, if dark { 0.14_f32 } else { 0.08_f32 })
            };
            let border_col = if is_selected {
                p.accent
            } else if is_search_hit {
                p.amber
            } else if is_hovered {
                p.ink_on(shape_tint, p.plinth)
            } else {
                p.border.lerp_to_gamma(shape_tint, 0.35_f32)
            };
            let border_w = if is_selected || is_search_hit {
                2.0_f32
            } else if is_hovered {
                1.6_f32
            } else {
                (1.15_f32 * scale.sqrt()).clamp(0.85_f32, 1.4_f32)
            };
            let stroke = Stroke::new(border_w, border_col);

            match node.shape {
                NodeShape::Box => {
                    painter.rect_filled(sr, CornerRadius::same(3), fill);
                    painter.rect_stroke(sr, CornerRadius::same(3), stroke, StrokeKind::Inside);
                }
                NodeShape::Rounded => {
                    let r = (8.0_f32 * scale).clamp(4.0_f32, 12.0_f32).round() as u8;
                    painter.rect_filled(sr, CornerRadius::same(r), fill);
                    painter.rect_stroke(sr, CornerRadius::same(r), stroke, StrokeKind::Inside);
                }
                NodeShape::Stadium => {
                    let r = (sr.height() * 0.5_f32).clamp(6.0_f32, 32.0_f32).round() as u8;
                    painter.rect_filled(sr, CornerRadius::same(r), fill);
                    painter.rect_stroke(sr, CornerRadius::same(r), stroke, StrokeKind::Inside);
                }
                NodeShape::Circle => {
                    let radius = sr.width().min(sr.height()) * 0.5_f32;
                    painter.circle_filled(sr.center(), radius, fill);
                    painter.circle_stroke(sr.center(), radius, stroke);
                }
                NodeShape::Diamond => {
                    let c = sr.center();
                    let pts = vec![
                        egui::pos2(c.x, sr.top()),
                        egui::pos2(sr.right(), c.y),
                        egui::pos2(c.x, sr.bottom()),
                        egui::pos2(sr.left(), c.y),
                    ];
                    painter.add(Shape::convex_polygon(pts, fill, stroke));
                }
            }

            // Text guaranteed WCAG AA via `p.ink_on`, scaled cleanly with zoom,
            // adaptively fitted inside the node interior, and strictly clipped to `sr.shrink(2.0)`.
            let clip_rect = sr.shrink(2.0_f32).intersect(canvas_clip);
            if !clip_rect.is_positive() || sr.width() < 12.0_f32 || sr.height() < 8.0_f32 {
                continue;
            }
            let (inner_w, inner_h) = match node.shape {
                NodeShape::Diamond => (
                    (sr.width() * 0.68_f32 - 4.0_f32).max(4.0_f32),
                    (sr.height() * 0.62_f32 - 4.0_f32).max(4.0_f32),
                ),
                NodeShape::Circle => (
                    (sr.width() * 0.78_f32 - 4.0_f32).max(4.0_f32),
                    (sr.height() * 0.78_f32 - 4.0_f32).max(4.0_f32),
                ),
                NodeShape::Stadium => (
                    (sr.width() - (sr.height() * 0.35_f32).max(8.0_f32)).max(4.0_f32),
                    (sr.height() - 4.0_f32).max(4.0_f32),
                ),
                NodeShape::Box | NodeShape::Rounded => (
                    (sr.width() - 6.0_f32).max(4.0_f32),
                    (sr.height() - 4.0_f32).max(4.0_f32),
                ),
            };

            let text_col = p.ink_on(p.text, fill);
            let mut node_font = (12.0_f32 * scale).clamp(7.0_f32, 20.0_f32);
            let mut galleys: Vec<Arc<egui::Galley>> = pn
                .lines
                .iter()
                .map(|line| {
                    painter.layout_no_wrap(line.clone(), FontId::proportional(node_font), text_col)
                })
                .collect();
            let max_w = galleys.iter().map(|g| g.size().x).fold(0.0_f32, f32::max);
            let line_h_raw = galleys
                .iter()
                .map(|g| g.size().y)
                .fold(node_font * 1.2_f32, f32::max);
            let total_h_raw = line_h_raw * pn.lines.len() as f32;

            if max_w > inner_w || total_h_raw > inner_h {
                let fit_w = if max_w > 0.1_f32 {
                    inner_w / max_w
                } else {
                    1.0_f32
                };
                let fit_h = if total_h_raw > 0.1_f32 {
                    inner_h / total_h_raw
                } else {
                    1.0_f32
                };
                let adjusted = (node_font * fit_w.min(fit_h)).clamp(5.0_f32, node_font);
                if (adjusted - node_font).abs() > 0.15_f32 {
                    node_font = adjusted;
                    galleys = pn
                        .lines
                        .iter()
                        .map(|line| {
                            fit_single_line_galley(
                                painter,
                                line,
                                FontId::proportional(node_font),
                                text_col,
                                inner_w,
                            )
                        })
                        .collect();
                } else if max_w > inner_w {
                    galleys = pn
                        .lines
                        .iter()
                        .map(|line| {
                            fit_single_line_galley(
                                painter,
                                line,
                                FontId::proportional(node_font),
                                text_col,
                                inner_w,
                            )
                        })
                        .collect();
                }
            }

            let line_h = galleys
                .iter()
                .map(|g| g.size().y)
                .fold(node_font * 1.2_f32, f32::max);
            let total_h = line_h * galleys.len() as f32;
            let top_y = sr.center().y - total_h * 0.5_f32;
            let text_painter = painter.with_clip_rect(clip_rect);
            for (li, galley) in galleys.into_iter().enumerate() {
                let sz = galley.size();
                let pos = egui::pos2(
                    sr.center().x - sz.x * 0.5_f32,
                    top_y + li as f32 * line_h + (line_h - sz.y) * 0.5_f32,
                );
                text_painter.galley(pos, galley, text_col);
            }
        }

        // 4. Edge label pills: hidden below 0.55 zoom unless hovered/focused so fixed-size
        // pills never collide with adjacent node boxes; smoothly faded in between 0.55..0.70,
        // with full labels always revealed on hover/selection above nodes.
        let mut placed_pills: Vec<Rect> = Vec::new();
        for pass_focused in [false, true] {
            for pe in &layout.edges {
                let e = &graph.edges[pe.edge_idx];
                let Some(lbl) = &e.label else {
                    continue;
                };
                let is_outgoing = focus_node == Some(e.from);
                let is_incoming = focus_node == Some(e.to);
                let is_hovered_edge = hovered_edge == Some(pe.edge_idx);
                let is_related = is_outgoing || is_incoming || is_hovered_edge;
                if is_related != pass_focused {
                    continue;
                }
                if scale < 0.55_f32 && !is_related {
                    continue;
                }
                let dimmed = focus_node.is_some() && !is_related;
                let zoom_fade = if is_related {
                    1.0_f32
                } else {
                    ((scale - 0.55_f32) / 0.15_f32).clamp(0.55_f32, 1.0_f32)
                };
                let col = if is_outgoing || is_hovered_edge {
                    outgoing_col
                } else if is_incoming {
                    incoming_col
                } else if dimmed {
                    default_edge_col.gamma_multiply(0.32_f32)
                } else {
                    default_edge_col
                };

                let edge_font = if is_related {
                    (10.5_f32 * scale).clamp(9.5_f32, 15.0_f32)
                } else {
                    (10.0_f32 * scale).clamp(7.0_f32, 15.0_f32)
                };
                let bg_alpha = if dimmed {
                    0.65_f32 * zoom_fade
                } else {
                    0.96_f32 * zoom_fade
                };
                let bg = p.panel.gamma_multiply(bg_alpha);
                let base_fg = p.ink_on(if is_related { col } else { p.text }, p.panel);
                let fg = if zoom_fade < 0.99_f32 {
                    base_fg.gamma_multiply(zoom_fade)
                } else {
                    base_fg
                };
                let display_lbl = if !is_related && scale < 0.72_f32 && lbl.chars().count() > 14 {
                    truncate_toolbar_title(lbl, 14)
                } else {
                    lbl.clone()
                };
                let galley =
                    painter.layout_no_wrap(display_lbl, FontId::proportional(edge_font), fg);
                let pad_x = if is_related {
                    (8.5_f32 * scale).clamp(6.0_f32, 11.0_f32)
                } else {
                    (7.5_f32 * scale).clamp(4.0_f32, 10.0_f32)
                };
                let pad_y = if is_related {
                    (4.0_f32 * scale).clamp(3.0_f32, 5.5_f32)
                } else {
                    (3.5_f32 * scale).clamp(2.0_f32, 5.0_f32)
                };
                let pill_size = galley.size() + egui::vec2(pad_x, pad_y);

                let mid = to_screen(pe.label_pos);
                let mut candidates = Vec::with_capacity(7);
                candidates.push(mid);
                if pe.points.len() >= 16 {
                    candidates.push(to_screen(pe.points[pe.points.len() / 3]));
                    candidates.push(to_screen(pe.points[(pe.points.len() * 2) / 3]));
                    let mid_idx = pe.points.len() / 2;
                    let tang = (to_screen(pe.points[mid_idx + 1])
                        - to_screen(pe.points[mid_idx - 1]))
                    .normalized();
                    if tang.length_sq() > 0.25_f32 {
                        let norm = egui::vec2(-tang.y, tang.x);
                        let nudge = pill_size.y * 0.75_f32 + 5.0_f32;
                        candidates.push(mid + norm * nudge);
                        candidates.push(mid - norm * nudge);
                    }
                    candidates.push(to_screen(pe.points[pe.points.len() / 4]));
                    candidates.push(to_screen(pe.points[(pe.points.len() * 3) / 4]));
                }

                let mut chosen_pill: Option<Rect> = None;
                for &cand in &candidates {
                    let cand_rect = Rect::from_center_size(cand, pill_size);
                    let hits_pill = placed_pills
                        .iter()
                        .any(|r| r.expand(2.0_f32).intersects(cand_rect));
                    let hits_node = node_screen_rects
                        .iter()
                        .any(|nr| nr.expand(2.0_f32).intersects(cand_rect));
                    if !hits_pill && !hits_node {
                        chosen_pill = Some(cand_rect);
                        break;
                    }
                }
                let Some(pill) = chosen_pill.or_else(|| {
                    if is_related || scale >= 0.85_f32 {
                        Some(Rect::from_center_size(candidates[0], pill_size))
                    } else {
                        None
                    }
                }) else {
                    continue;
                };

                placed_pills.push(pill);
                let pill_r = (4.0_f32 * scale).clamp(2.0_f32, 5.0_f32).round() as u8;
                let border_col = if is_related {
                    col
                } else {
                    p.border.gamma_multiply(zoom_fade)
                };
                painter.rect_filled(pill, CornerRadius::same(pill_r), bg);
                painter.rect_stroke(
                    pill,
                    CornerRadius::same(pill_r),
                    Stroke::new(if is_related { 1.0_f32 } else { 0.75_f32 }, border_col),
                    StrokeKind::Inside,
                );
                painter.galley(
                    egui::pos2(
                        pill.center().x - galley.size().x * 0.5_f32,
                        pill.center().y - galley.size().y * 0.5_f32,
                    ),
                    galley,
                    fg,
                );
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn paint_sequence(
        &self,
        painter: &egui::Painter,
        seq: &SequenceModel,
        layout: &SeqLayout,
        to_screen: &impl Fn(Pos2) -> Pos2,
        rect_to_screen: &impl Fn(Rect) -> Rect,
        scale: f32,
        focus_part: Option<usize>,
        hovered_part: Option<usize>,
        p: theme::Palette,
        dark: bool,
    ) {
        // 1. Control bands (`loop`, `alt`, `opt`, etc.)
        for band in &seq.bands {
            if let (Some(&y0), Some(&y1)) = (
                layout.row_y.get(band.start_row),
                layout.row_y.get(band.end_row),
            ) {
                let left_x = layout.participant_x.first().copied().unwrap_or(0.0) - 72.0_f32;
                let right_x = layout.participant_x.last().copied().unwrap_or(160.0) + 72.0_f32;
                let world_r = Rect::from_min_max(
                    egui::pos2(left_x, y0 - 22.0_f32),
                    egui::pos2(right_x, y1 + 18.0_f32),
                );
                let sr = rect_to_screen(world_r);
                let fill = p
                    .panel
                    .lerp_to_gamma(p.amber, if dark { 0.12_f32 } else { 0.08_f32 });
                painter.rect_filled(sr, 5, fill);
                painter.rect_stroke(
                    sr,
                    5,
                    Stroke::new(1.0_f32, p.amber.gamma_multiply(0.55_f32)),
                    StrokeKind::Inside,
                );
                let tag = if band.label.is_empty() {
                    band.kind.clone()
                } else {
                    format!("{} · {}", band.kind, band.label)
                };
                let fg = p.ink_on(p.amber, fill);
                let band_clip = sr.shrink(2.0_f32).intersect(painter.clip_rect());
                if band_clip.is_positive() {
                    let band_font = (10.5_f32 * scale).clamp(7.0_f32, 16.0_f32);
                    let pad_x = (8.0_f32 * scale).clamp(4.0_f32, 10.0_f32);
                    let pad_y = (5.0_f32 * scale).clamp(2.0_f32, 7.0_f32);
                    let galley = fit_single_line_galley(
                        painter,
                        &tag,
                        FontId::monospace(band_font),
                        fg,
                        (sr.width() - pad_x * 2.0_f32).max(8.0_f32),
                    );
                    painter
                        .with_clip_rect(band_clip)
                        .galley(egui::pos2(sr.left() + pad_x, sr.top() + pad_y), galley, fg);
                }
            }
        }

        // 2. Vertical dashed lifelines
        for (pi, &px) in layout.participant_x.iter().enumerate() {
            let active = focus_part == Some(pi);
            let col = if active {
                p.accent
            } else {
                p.border.lerp_to_gamma(p.muted, 0.35_f32)
            };
            let top = to_screen(egui::pos2(px, layout.lifeline_top));
            let bot = to_screen(egui::pos2(px, layout.lifeline_bottom));
            let dash = (6.0_f32 * scale).clamp(3.0_f32, 12.0_f32);
            let gap = (5.0_f32 * scale).clamp(2.5_f32, 10.0_f32);
            painter.extend(Shape::dashed_line(
                &[top, bot],
                Stroke::new(if active { 1.6_f32 } else { 1.1_f32 }, col),
                dash,
                gap,
            ));
        }

        // 3. Messages
        let out_col = p.ink(theme::ACCENT);
        let in_col = p.ink(theme::BLUE);
        for (mi, msg) in seq.messages.iter().enumerate() {
            let y = layout.row_y[mi];
            let x_from = layout.participant_x[msg.from];
            let x_to = layout.participant_x[msg.to];

            let is_out = focus_part == Some(msg.from);
            let is_in = focus_part == Some(msg.to);
            let related = is_out || is_in;
            let dimmed = focus_part.is_some() && !related;
            let col = if is_out {
                out_col
            } else if is_in {
                in_col
            } else if dimmed {
                p.muted.gamma_multiply(0.35_f32)
            } else {
                p.text.gamma_multiply(0.86_f32)
            };
            let stroke = Stroke::new(if related { 1.85_f32 } else { 1.3_f32 }, col);
            let arrow_len = (9.0_f32 * scale.sqrt()).clamp(6.0_f32, 13.0_f32);

            let label_anchor = if msg.from == msg.to {
                let p0 = to_screen(egui::pos2(x_from, y - 6.0_f32));
                let p1 = to_screen(egui::pos2(x_from + 46.0_f32, y - 6.0_f32));
                let p2 = to_screen(egui::pos2(x_from + 46.0_f32, y + 12.0_f32));
                let p3 = to_screen(egui::pos2(x_from, y + 12.0_f32));
                if msg.dashed {
                    painter.extend(Shape::dashed_line(&[p0, p1, p2, p3], stroke, 5.0_f32, 4.0_f32));
                } else {
                    painter.add(Shape::line(vec![p0, p1, p2, p3], stroke));
                }
                paint_arrowhead(painter, p3, egui::vec2(-1.0_f32, 0.0_f32), arrow_len, col);
                egui::pos2(p1.x + 6.0_f32, (p1.y + p2.y) * 0.5_f32)
            } else {
                let a = to_screen(egui::pos2(x_from, y));
                let b = to_screen(egui::pos2(x_to, y));
                if msg.dashed {
                    painter.extend(Shape::dashed_line(&[a, b], stroke, 6.0_f32, 4.0_f32));
                } else {
                    painter.line_segment([a, b], stroke);
                }
                let dir = if b.x >= a.x {
                    egui::vec2(1.0_f32, 0.0_f32)
                } else {
                    egui::vec2(-1.0_f32, 0.0_f32)
                };
                if msg.cross_end {
                    let s = arrow_len * 0.5_f32;
                    painter.line_segment([b - egui::vec2(s, s), b + egui::vec2(s, s)], stroke);
                    painter.line_segment([b - egui::vec2(s, -s), b + egui::vec2(s, -s)], stroke);
                } else if msg.async_arrow {
                    let back = b - dir * arrow_len;
                    let wing = egui::vec2(-dir.y, dir.x) * (arrow_len * 0.45_f32);
                    painter.line_segment([b, back + wing], stroke);
                    painter.line_segment([b, back - wing], stroke);
                } else {
                    paint_arrowhead(painter, b, dir, arrow_len, col);
                }
                egui::pos2((a.x + b.x) * 0.5_f32, a.y - 10.0_f32 * scale.clamp(0.7_f32, 1.2_f32))
            };

            let display_msg = if seq.autonumber {
                format!("{}. {}", mi + 1, msg.label)
            } else {
                msg.label.clone()
            };
            if !display_msg.trim().is_empty() && (scale >= 0.55_f32 || related) {
                let font_sz = (10.0_f32 * scale).clamp(7.0_f32, 15.0_f32);
                let pill_bg = p.panel.gamma_multiply(if dimmed { 0.65_f32 } else { 0.94_f32 });
                let fg = p.ink_on(if related { col } else { p.text }, pill_bg);
                let galley =
                    painter.layout_no_wrap(display_msg, FontId::proportional(font_sz), fg);
                let pad_x = (8.0_f32 * scale).clamp(4.0_f32, 10.0_f32);
                let pad_y = (4.0_f32 * scale).clamp(2.0_f32, 5.0_f32);
                let pill = if msg.from == msg.to {
                    Rect::from_min_size(
                        egui::pos2(
                            label_anchor.x,
                            label_anchor.y - (galley.size().y + pad_y) * 0.5_f32,
                        ),
                        galley.size() + egui::vec2(pad_x, pad_y),
                    )
                } else {
                    Rect::from_center_size(label_anchor, galley.size() + egui::vec2(pad_x, pad_y))
                };
                painter.rect_filled(pill, 4, pill_bg);
                painter.galley(
                    egui::pos2(
                        pill.left() + pad_x * 0.5_f32,
                        pill.center().y - galley.size().y * 0.5_f32,
                    ),
                    galley,
                    fg,
                );
            }
        }

        // 4. Notes
        for note in &seq.notes {
            let y = layout
                .row_y
                .get(note.row)
                .copied()
                .map(|v| v - 22.0_f32)
                .unwrap_or(layout.lifeline_bottom - 20.0_f32);
            let x0 = layout.participant_x[note.from].min(layout.participant_x[note.to]);
            let x1 = layout.participant_x[note.from].max(layout.participant_x[note.to]);
            let center = to_screen(egui::pos2((x0 + x1) * 0.5_f32, y));
            let fill = p.panel.lerp_to_gamma(p.amber, if dark { 0.22_f32 } else { 0.16_f32 });
            let fg = p.ink_on(p.text, fill);
            let galley = painter.layout_no_wrap(
                note.text.clone(),
                FontId::proportional((10.0_f32 * scale).clamp(7.0_f32, 15.0_f32)),
                fg,
            );
            let nr = Rect::from_center_size(center, galley.size() + egui::vec2(12.0_f32, 6.0_f32));
            painter.rect_filled(nr, 4, fill);
            painter.rect_stroke(nr, 4, Stroke::new(0.85_f32, p.amber), StrokeKind::Inside);
            painter.galley(
                egui::pos2(nr.left() + 6.0_f32, nr.center().y - galley.size().y * 0.5_f32),
                galley,
                fg,
            );
        }

        // 5. Participant header & footer boxes
        for (pi, part) in seq.participants.iter().enumerate() {
            let is_sel = self.selected == Some(pi);
            let is_hov = hovered_part == Some(pi);
            let is_hit = self.node_matches_search(pi);
            let fill = if is_sel {
                p.panel.lerp_to_gamma(p.accent, if dark { 0.28_f32 } else { 0.18_f32 })
            } else if is_hov {
                p.hover
            } else {
                p.panel
            };
            let stroke = Stroke::new(
                if is_sel || is_hit { 2.0_f32 } else { 1.2_f32 },
                if is_sel {
                    p.accent
                } else if is_hit {
                    p.amber
                } else {
                    p.border
                },
            );
            let fg = p.ink_on(p.text, fill);
            let base_font_sz = (12.0_f32 * scale).clamp(7.0_f32, 20.0_f32);
            let display = if part.is_actor {
                format!("◉ {}", part.label)
            } else {
                part.label.clone()
            };
            let seq_clip = painter.clip_rect();
            for r in [layout.header_rects[pi], layout.footer_rects[pi]] {
                let sr = rect_to_screen(r);
                painter.rect_filled(sr, 6, fill);
                painter.rect_stroke(sr, 6, stroke, StrokeKind::Inside);
                let clip_rect = sr.shrink(2.0_f32).intersect(seq_clip);
                if clip_rect.is_positive() && sr.width() >= 12.0_f32 && sr.height() >= 8.0_f32 {
                    let inner_w = (sr.width() - 6.0_f32).max(4.0_f32);
                    let mut font_sz = base_font_sz;
                    let mut galley =
                        painter.layout_no_wrap(display.clone(), FontId::proportional(font_sz), fg);
                    if galley.size().x > inner_w {
                        let fit = (inner_w / galley.size().x.max(0.1_f32)).min(1.0_f32);
                        font_sz = (font_sz * fit).clamp(5.0_f32, font_sz);
                        galley = fit_single_line_galley(
                            painter,
                            &display,
                            FontId::proportional(font_sz),
                            fg,
                            inner_w,
                        );
                    }
                    let pos = egui::pos2(
                        sr.center().x - galley.size().x * 0.5_f32,
                        sr.center().y - galley.size().y * 0.5_f32,
                    );
                    painter.with_clip_rect(clip_rect).galley(pos, galley, fg);
                }
            }
        }
    }

    fn show_inspector_card(
        &mut self,
        ui: &mut Ui,
        card_rect: Rect,
        sel_idx: usize,
        p: theme::Palette,
        dark: bool,
    ) {
        let mut next_selection = self.selected;
        ui.scope_builder(
            UiBuilder::new()
                .id_salt(("diagram-node-inspector", sel_idx))
                .max_rect(card_rect)
                .layout(egui::Layout::top_down(egui::Align::Min)),
            |ui| {
                let frame = egui::Frame::new()
                    .fill(p.panel)
                    .stroke(Stroke::new(1.0_f32, p.border))
                    .corner_radius(8)
                    .inner_margin(egui::Margin::same(10))
                    .show(ui, |ui| {
                        ui.set_width((card_rect.width() - 22.0_f32).max(120.0_f32));
                        match &self.model {
                            DiagramModel::Graph(g) => {
                                let Some(node) = g.nodes.get(sel_idx) else {
                                    next_selection = None;
                                    return;
                                };
                                ui.horizontal(|ui| {
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(node.label.replace('\n', " "))
                                                .size(13.5_f32)
                                                .strong()
                                                .color(p.ink_on(p.text, p.panel)),
                                        )
                                        .truncate(),
                                    );
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            if ui.small_button("×").on_hover_text("Close").clicked()
                                            {
                                                next_selection = None;
                                            }
                                        },
                                    );
                                });
                                ui.horizontal_wrapped(|ui| {
                                    diagram_pill(ui, &node.id, p.muted, p);
                                    diagram_pill(ui, node.shape.label(), p.accent, p);
                                    if let Some(cid) = node.cluster {
                                        if let Some(c) = g.clusters.get(cid) {
                                            diagram_pill(ui, &c.label, p.ink(theme::BLUE), p);
                                        }
                                    }
                                });
                                if let Some(detail) = &node.detail {
                                    ui.add_space(4.0_f32);
                                    ui.label(
                                        RichText::new(detail)
                                            .monospace()
                                            .size(11.0_f32)
                                            .color(p.muted),
                                    );
                                }
                                ui.separator();
                                let incoming: Vec<(usize, Option<&str>)> = g
                                    .edges
                                    .iter()
                                    .filter(|e| e.to == sel_idx)
                                    .map(|e| (e.from, e.label.as_deref()))
                                    .collect();
                                let outgoing: Vec<(usize, Option<&str>)> = g
                                    .edges
                                    .iter()
                                    .filter(|e| e.from == sel_idx)
                                    .map(|e| (e.to, e.label.as_deref()))
                                    .collect();
                                egui::ScrollArea::vertical()
                                    .id_salt(("diagram-inspector-scroll", sel_idx))
                                    .max_height((card_rect.height() - 104.0_f32).max(60.0_f32))
                                    .show(ui, |ui| {
                                        ui.label(
                                            RichText::new(format!("Incoming ({})", incoming.len()))
                                                .size(11.5_f32)
                                                .strong()
                                                .color(p.ink_on(theme::BLUE, p.panel)),
                                        );
                                        if incoming.is_empty() {
                                            ui.weak("None");
                                        } else {
                                            for (src, lbl) in incoming {
                                                let name = g.nodes[src].label.replace('\n', " ");
                                                let text = match lbl {
                                                    Some(l) => format!("← {name} [{l}]"),
                                                    None => format!("← {name}"),
                                                };
                                                if ui.small_button(text).clicked() {
                                                    next_selection = Some(src);
                                                }
                                            }
                                        }
                                        ui.add_space(4.0_f32);
                                        ui.label(
                                            RichText::new(format!("Outgoing ({})", outgoing.len()))
                                                .size(11.5_f32)
                                                .strong()
                                                .color(p.ink_on(theme::ACCENT, p.panel)),
                                        );
                                        if outgoing.is_empty() {
                                            ui.weak("None");
                                        } else {
                                            for (dst, lbl) in outgoing {
                                                let name = g.nodes[dst].label.replace('\n', " ");
                                                let text = match lbl {
                                                    Some(l) => format!("→ {name} [{l}]"),
                                                    None => format!("→ {name}"),
                                                };
                                                if ui.small_button(text).clicked() {
                                                    next_selection = Some(dst);
                                                }
                                            }
                                        }
                                    });
                            }
                            DiagramModel::Sequence(seq) => {
                                let Some(part) = seq.participants.get(sel_idx) else {
                                    next_selection = None;
                                    return;
                                };
                                ui.horizontal(|ui| {
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(&part.label)
                                                .size(13.5_f32)
                                                .strong()
                                                .color(p.ink_on(p.text, p.panel)),
                                        )
                                        .truncate(),
                                    );
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            if ui.small_button("×").on_hover_text("Close").clicked()
                                            {
                                                next_selection = None;
                                            }
                                        },
                                    );
                                });
                                diagram_pill(
                                    ui,
                                    if part.is_actor { "Actor" } else { "Participant" },
                                    p.accent,
                                    p,
                                );
                                ui.separator();
                                let sent: Vec<(usize, &str)> = seq
                                    .messages
                                    .iter()
                                    .filter(|m| m.from == sel_idx)
                                    .map(|m| (m.to, m.label.as_str()))
                                    .collect();
                                let recv: Vec<(usize, &str)> = seq
                                    .messages
                                    .iter()
                                    .filter(|m| m.to == sel_idx)
                                    .map(|m| (m.from, m.label.as_str()))
                                    .collect();
                                egui::ScrollArea::vertical()
                                    .id_salt(("seq-inspector-scroll", sel_idx))
                                    .max_height((card_rect.height() - 96.0_f32).max(60.0_f32))
                                    .show(ui, |ui| {
                                        ui.label(
                                            RichText::new(format!("Sent ({})", sent.len()))
                                                .size(11.5_f32)
                                                .strong()
                                                .color(p.ink_on(theme::ACCENT, p.panel)),
                                        );
                                        for (to, msg) in sent {
                                            let target = &seq.participants[to].label;
                                            let text = if msg.is_empty() {
                                                format!("→ {target}")
                                            } else {
                                                format!("→ {target}: {msg}")
                                            };
                                            if ui.small_button(text).clicked() {
                                                next_selection = Some(to);
                                            }
                                        }
                                        ui.add_space(4.0_f32);
                                        ui.label(
                                            RichText::new(format!("Received ({})", recv.len()))
                                                .size(11.5_f32)
                                                .strong()
                                                .color(p.ink_on(theme::BLUE, p.panel)),
                                        );
                                        for (from, msg) in recv {
                                            let src = &seq.participants[from].label;
                                            let text = if msg.is_empty() {
                                                format!("← {src}")
                                            } else {
                                                format!("← {src}: {msg}")
                                            };
                                            if ui.small_button(text).clicked() {
                                                next_selection = Some(from);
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
            },
        );
        self.selected = next_selection;
    }
}

fn compute_fit_scale(viewport: Rect, bounds: Rect) -> f32 {
    ((viewport.width() - 28.0_f32).max(40.0_f32) / bounds.width().max(1.0_f32))
        .min((viewport.height() - 28.0_f32).max(40.0_f32) / bounds.height().max(1.0_f32))
        .clamp(MIN_ZOOM, 1.35_f32)
}

fn truncate_toolbar_title(title: &str, max_chars: usize) -> String {
    let mut chars = title.chars();
    let prefix: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        let trimmed: String = prefix
            .chars()
            .take(max_chars.saturating_sub(1))
            .collect();
        format!("{trimmed}…")
    } else {
        prefix
    }
}

fn fit_single_line_galley(
    painter: &egui::Painter,
    text: &str,
    font: FontId,
    color: Color32,
    max_width: f32,
) -> Arc<egui::Galley> {
    let full = painter.layout_no_wrap(text.to_owned(), font.clone(), color);
    if full.size().x <= max_width || max_width <= 6.0_f32 {
        return full;
    }
    let chars: Vec<char> = text.chars().collect();
    if chars.len() <= 2 {
        return full;
    }
    let mut lo = 1usize;
    let mut hi = chars.len() - 1;
    let mut best = painter.layout_no_wrap("…".to_owned(), font.clone(), color);
    while lo <= hi {
        let mid = (lo + hi) / 2;
        let mut candidate: String = chars[..mid].iter().collect();
        candidate.push('…');
        let g = painter.layout_no_wrap(candidate, font.clone(), color);
        if g.size().x <= max_width {
            best = g;
            lo = mid + 1;
        } else {
            if mid == 0 {
                break;
            }
            hi = mid - 1;
        }
    }
    best
}

fn dist_sq_point_to_segment(pt: Pos2, a: Pos2, b: Pos2) -> f32 {
    let ab = b - a;
    let len_sq = ab.length_sq();
    if len_sq <= 1e-6_f32 {
        return (pt - a).length_sq();
    }
    let ap = pt - a;
    let t = ((ap.x * ab.x + ap.y * ab.y) / len_sq).clamp(0.0_f32, 1.0_f32);
    let proj = a + ab * t;
    (pt - proj).length_sq()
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
    let perp = egui::vec2(-u.y, u.x);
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
            painter.circle_filled(egui::pos2(x, y), 1.0_f32, dot_col);
        }
    }
}

fn diagram_hud_btn(
    ui: &mut Ui,
    label: &str,
    color: Color32,
    active: bool,
    active_bg: Color32,
    mono: bool,
) -> egui::Response {
    let mut rt = RichText::new(label).size(11.0_f32).color(color);
    if mono {
        rt = rt.monospace();
    }
    ui.add(
        egui::Button::new(rt)
            .fill(if active {
                active_bg
            } else {
                Color32::TRANSPARENT
            })
            .stroke(Stroke::NONE)
            .corner_radius(CornerRadius::same(5))
            .min_size(Vec2::new(18.0_f32, 20.0_f32)),
    )
    .on_hover_cursor(CursorIcon::PointingHand)
}

fn diagram_hud_divider(ui: &mut Ui, border: Color32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(5.0_f32, 16.0_f32), Sense::hover());
    if ui.is_rect_visible(rect) {
        let x = rect.center().x;
        ui.painter().line_segment(
            [
                egui::pos2(x, rect.top() + 2.5_f32),
                egui::pos2(x, rect.bottom() - 2.5_f32),
            ],
            Stroke::new(1.0_f32, border.gamma_multiply(0.75_f32)),
        );
    }
}

fn diagram_pill(ui: &mut Ui, text: &str, color: Color32, p: theme::Palette) {
    let ink = p.ink_on(color, p.plinth);
    egui::Frame::new()
        .fill(p.plinth)
        .stroke(Stroke::new(0.75_f32, p.hairline))
        .corner_radius(5)
        .inner_margin(egui::Margin::symmetric(7, 2))
        .show(ui, |ui| {
            ui.add(
                egui::Label::new(
                    RichText::new(text)
                        .monospace()
                        .size(11.5_f32)
                        .color(ink),
                )
                .wrap_mode(egui::TextWrapMode::Extend)
                .selectable(false),
            );
        });
}

pub fn register(reg: &mut RendererRegistry) {
    reg.register(Arc::new(DiagramRenderer::new()));
}
