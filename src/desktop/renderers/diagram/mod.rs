//! Pure-Rust interactive Graphviz DOT & Mermaid diagram parser, layout engine, and canvas.

mod detect;
mod layout;
mod model;
mod parse_dot;
mod parse_mermaid;
mod parse_mermaid_extra;
mod view;

use super::RendererRegistry;
use std::sync::Arc;

pub(crate) use view::render_inline_diagram;

const MAX_DIAGRAM_BYTES: u64 = 4 * 1024 * 1024;
const MIN_ZOOM: f32 = 0.15;
const MAX_ZOOM: f32 = 4.0;

pub fn register(reg: &mut RendererRegistry) {
    reg.register(Arc::new(view::DiagramRenderer::new()));
}
