//! Read resolved stroke centerlines in the same page space as the SVG renderer.
use crate::desktop::theme;
use eframe::egui::{self, Pos2, Rect, RichText, Stroke, Ui};
use resvg::{tiny_skia::PathSegment, usvg};
use sha2::{Digest, Sha256};

pub(super) struct Drawing {
    paths: Vec<Vec<Pos2>>,
    page: egui::Vec2,
    bounds: Rect,
    closed: usize,
    digest: String,
}

impl Drawing {
    pub fn inspect(tree: &usvg::Tree, bytes: &[u8]) -> Option<Self> {
        let mut drawing = Self {
            paths: Vec::new(),
            bounds: Rect::NOTHING,
            closed: 0,
            page: egui::vec2(tree.size().width(), tree.size().height()),
            digest: String::new(),
        };
        let mut remaining = 40_000;
        drawing.visit(tree.root(), &mut remaining)?;
        if drawing.paths.is_empty() {
            return None;
        }
        drawing.digest = format!("{:x}", Sha256::digest(bytes));
        Some(drawing)
    }

    fn visit(&mut self, group: &usvg::Group, remaining: &mut usize) -> Option<()> {
        if group.clip_path().is_some()
            || group.mask().is_some()
            || !group.filters().is_empty()
            || group.opacity().get() != 1.0
        {
            return None;
        }
        for node in group.children() {
            let path = match node {
                usvg::Node::Group(g) => {
                    self.visit(g, remaining)?;
                    continue;
                }
                usvg::Node::Path(p) if !p.is_visible() => continue,
                usvg::Node::Path(p) => p,
                _ => return None,
            };
            let stroke = path.stroke()?;
            if path.fill().is_some() || stroke.dasharray().is_some() || stroke.opacity().get() == 0.
            {
                return None;
            }
            let mapped = |mut p: resvg::tiny_skia::Point| {
                path.abs_transform().map_point(&mut p);
                egui::pos2(p.x, p.y)
            };
            let mut current = Vec::new();
            for segment in path.data().segments() {
                *remaining = remaining.checked_sub(1)?;
                match segment {
                    PathSegment::MoveTo(p) => {
                        self.finish(&mut current)?;
                        current.push(mapped(p));
                    }
                    PathSegment::LineTo(p) if !current.is_empty() => current.push(mapped(p)),
                    PathSegment::Close if !current.is_empty() => {
                        if current.first() != current.last() {
                            current.push(current[0]);
                        }
                        self.finish(&mut current)?;
                    }
                    _ => return None,
                }
            }
            self.finish(&mut current)?;
        }
        Some(())
    }

    fn finish(&mut self, path: &mut Vec<Pos2>) -> Option<()> {
        if path.is_empty() {
            return Some(());
        }
        if path.len() < 2 || self.paths.len() == 2048 {
            return None;
        }
        for p in path.iter() {
            if !p.is_finite() {
                return None;
            }
            self.bounds.extend_with(*p);
        }
        self.closed += usize::from(path.first() == path.last());
        self.paths.push(std::mem::take(path));
        Some(())
    }

    fn dimensions(&self) -> (String, String) {
        let mm = 25.4_f32 / 96.0_f32;
        (
            format!(
                "{:.3} × {:.3} mm",
                self.bounds.width() * mm,
                self.bounds.height() * mm
            ),
            format!("{:.3} × {:.3} mm", self.page.x * mm, self.page.y * mm),
        )
    }

    pub fn page_size(&self) -> egui::Vec2 {
        self.page
    }

    pub fn info_bar(&self, ui: &mut Ui, name: &str) {
        let p = theme::palette(ui);
        let (span, page) = self.dimensions();
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0_f32;
            ui.label(
                RichText::new(format!(
                    "Centerline bounds: {span} · {} closed · {} open",
                    self.closed,
                    self.paths.len() - self.closed
                ))
                .monospace()
                .small()
                .color(p.muted),
            );
            if ui
                .small_button("Copy dimensions")
                .on_hover_text("Copy SVG centerline bounds, page dimensions, and SHA-256")
                .clicked()
            {
                ui.ctx().copy_text(format!(
                    "{name}\nSHA-256: {}\nSVG centerline bounds: {span}\nSVG page: {page}\nPaths: {} closed, {} open\nSVG page units at 96 px/in; no stroke width or tool offset included.\n",
                    self.digest,
                    self.closed,
                    self.paths.len() - self.closed
                ));
            }
        });
    }

    pub fn paint(&self, ui: &Ui, rect: Rect, scale: f32, pan: egui::Vec2) {
        let pal = theme::palette(ui);
        let bg = pal.plinth;
        let line_color = pal.ink_on(crate::desktop::neural::TEAL, bg);
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 5.0_f32, bg);
        if !(scale.is_finite() && scale > 0.0_f32 && self.page.x > 0.0_f32 && self.page.y > 0.0_f32)
        {
            return;
        }
        let origin = rect.center() + pan - self.page * scale * 0.5_f32;
        let page_rect = Rect::from_min_size(origin, self.page * scale);
        painter.rect_stroke(
            page_rect,
            0.0_f32,
            Stroke::new(0.85_f32, pal.hairline),
            egui::StrokeKind::Outside,
        );
        // Clip to the SVG page intersected with the viewport, including drawings extending past it.
        let clip = rect.intersect(page_rect.expand(1.5_f32));
        if !(clip.width() > 0.0_f32 && clip.height() > 0.0_f32) {
            return;
        }
        let ink = painter.with_clip_rect(clip);
        let stroke = Stroke::new(1.6_f32, line_color);
        for contour in &self.paths {
            ink.add(egui::Shape::line(
                contour
                    .iter()
                    .map(|pt| origin + pt.to_vec2() * scale)
                    .collect(),
                stroke,
            ));
        }
    }
}
