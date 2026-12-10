//! Jupyter Notebook (`.ipynb`) renderer plus first-class `RendererRegistry`
//! registrations for passive HTML documents and Office containers.

pub(crate) mod office;
mod parse;
mod view;

use crate::desktop::html_view;
use crate::desktop::renderers::{
    FileProbe, FileRenderer, RenderInput, RenderProfile, RenderedView, RendererDescriptor,
    RendererGroup, RendererRegistry,
};
use parse::ParsedNotebook;
use std::path::PathBuf;
use std::sync::Arc;
use view::NotebookView;

const MAX_NOTEBOOK_BYTES: u64 = 32 * 1024 * 1024;
const MAX_CELLS: usize = 2_000;

pub fn register(reg: &mut RendererRegistry) {
    reg.register(Arc::new(NotebookRenderer::new()));
    reg.register(html_view::renderer());
    office::register(reg);
}

// ---------------------------------------------------------------------------
// Jupyter Notebook (`.ipynb`) Renderer (`builtin.notebook`)
// ---------------------------------------------------------------------------

pub struct NotebookRenderer {
    descriptor: RendererDescriptor,
}

impl NotebookRenderer {
    pub fn new() -> Self {
        Self {
            descriptor: RendererDescriptor::builtin(
                "builtin.notebook",
                "Notebook",
                RendererGroup::Primary,
                94,
                Some(MAX_NOTEBOOK_BYTES),
                true,
                "Interactive Jupyter Notebook viewer with Markdown, syntax-highlighted code, inline plots, and tracebacks",
            ),
        }
    }
}

impl Default for NotebookRenderer {
    fn default() -> Self {
        Self::new()
    }
}

impl FileRenderer for NotebookRenderer {
    fn descriptor(&self) -> &RendererDescriptor {
        &self.descriptor
    }

    fn score(&self, probe: &FileProbe, _profile: RenderProfile) -> Option<i16> {
        let fmt = probe.format_id.to_ascii_lowercase();
        let ext = probe.ext.to_ascii_lowercase();
        let mime = probe.declared_mime.to_ascii_lowercase();
        if matches!(
            fmt.as_str(),
            "ipynb" | "jupyter" | "jupyter-notebook" | "notebook"
        ) || ext == "ipynb"
            || mime.contains("ipynb")
            || probe.filename.to_ascii_lowercase().ends_with(".ipynb")
        {
            return Some(94);
        }
        None
    }

    fn render(&self, input: &RenderInput) -> Result<Box<dyn RenderedView>, String> {
        let (text, truncated) = input.read_text_capped(MAX_NOTEBOOK_BYTES)?;
        if truncated {
            return Err("Notebook exceeds the 32 MiB preview limit.".into());
        }
        let base_dir = if input.allow_adjacent_resources {
            input
                .path
                .as_ref()
                .and_then(|p| p.parent().map(PathBuf::from))
        } else {
            None
        };
        let notebook = ParsedNotebook::parse(&text)?;
        Ok(Box::new(NotebookView::new(notebook, base_dir)))
    }
}
