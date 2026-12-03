//! Unified multi-view viewer shell widget (header bar, WCAG AA multi-view
//! switcher pills, capability-driven actions, collapsible Ctrl+F find bar,
//! fallback diagnostics banner, and calm bottom metadata strip).
//!
//! Any desktop surface (Artifacts sheet, File Desk, Delivery Desk, Focus Drawer
//! quick-peek, File History) can embed `ViewerShell` directly.

use super::{
    FileProbe, FormatPresentation, MetadataChip, ProbeConfidence, RenderInput, RenderOutcome,
    RenderProfile, RendererRegistry, ShellAction, ViewCapabilities, ViewCommand,
};
use crate::desktop::theme;
use eframe::egui::{self, Color32, CornerRadius, Margin, RichText, Stroke};
use std::sync::Arc;
use std::time::Duration;

const COPIED_FEEDBACK_SECS: f64 = 1.8;
const FOOTER_RESERVE_PX: f32 = 34.0;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProvenanceBadge {
    pub sha256: String,
    pub verified: bool,
    pub label: Option<String>,
}

impl ProvenanceBadge {
    pub fn verified(sha256: impl Into<String>) -> Self {
        Self {
            sha256: sha256.into(),
            verified: true,
            label: None,
        }
    }

    pub fn unverified(sha256: impl Into<String>) -> Self {
        Self {
            sha256: sha256.into(),
            verified: false,
            label: None,
        }
    }

    pub fn with_label(mut self, label: impl Into<String>) -> Self {
        self.label = Some(label.into());
        self
    }

    pub fn short_hash(&self) -> &str {
        let end = self
            .sha256
            .char_indices()
            .nth(8)
            .map(|(idx, _)| idx)
            .unwrap_or(self.sha256.len());
        &self.sha256[..end]
    }
}

pub struct ViewerShell {
    registry: Arc<RendererRegistry>,
    pub input: Option<RenderInput>,
    pub outcome: Option<RenderOutcome>,
    pub error: Option<String>,
    pub profile: RenderProfile,
    pub find_open: bool,
    pub find_query: String,
    find_just_opened: bool,
    pending_find_sync: bool,
    pub wrap_enabled: bool,
    pub breadcrumbs: Vec<String>,
    pub copied_until: Option<f64>,
    pub show_diagnostics: bool,
    pub provenance: Option<ProvenanceBadge>,
    id_salt: egui::Id,
}

impl Default for ViewerShell {
    fn default() -> Self {
        Self::with_registry(RendererRegistry::standard())
    }
}

impl ViewerShell {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_registry(registry: Arc<RendererRegistry>) -> Self {
        Self {
            registry,
            input: None,
            outcome: None,
            error: None,
            profile: RenderProfile::FullDesk,
            find_open: false,
            find_query: String::new(),
            find_just_opened: false,
            pending_find_sync: false,
            wrap_enabled: false,
            breadcrumbs: Vec::new(),
            copied_until: None,
            show_diagnostics: false,
            provenance: None,
            id_salt: egui::Id::new("viewer-shell"),
        }
    }

    pub fn with_id_salt(mut self, salt: impl std::hash::Hash) -> Self {
        self.id_salt = egui::Id::new(salt);
        self
    }

    pub fn set_breadcrumbs(&mut self, breadcrumbs: Vec<String>) {
        self.breadcrumbs = breadcrumbs;
    }

    pub fn set_provenance(&mut self, provenance: Option<ProvenanceBadge>) {
        self.provenance = provenance;
    }

    pub fn clear(&mut self) {
        self.input = None;
        self.outcome = None;
        self.error = None;
        self.find_open = false;
        self.find_query.clear();
        self.find_just_opened = false;
        self.pending_find_sync = false;
        self.wrap_enabled = false;
        self.breadcrumbs.clear();
        self.copied_until = None;
        self.show_diagnostics = false;
        self.provenance = None;
    }

    pub fn is_open(&self) -> bool {
        self.input.is_some()
    }

    pub fn active_renderer_id(&self) -> Option<&str> {
        self.outcome.as_ref().map(|o| o.active_id.as_str())
    }

    pub fn active_probe(&self) -> Option<&FileProbe> {
        self.input.as_ref().map(|i| &i.probe)
    }

    pub fn last_error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// Open a new `RenderInput` and cache it so switching renderers is instantaneous.
    pub fn open_input(
        &mut self,
        input: RenderInput,
        preferred_id: Option<&str>,
        profile: RenderProfile,
    ) {
        self.profile = profile;
        self.find_open = false;
        self.find_query.clear();
        self.find_just_opened = false;
        self.pending_find_sync = false;
        self.wrap_enabled = false;
        self.show_diagnostics = false;
        self.copied_until = None;

        match self
            .registry
            .render_with_fallback(&input, preferred_id, profile)
        {
            Ok(outcome) => {
                self.outcome = Some(outcome);
                self.error = None;
            }
            Err(err) => {
                self.outcome = None;
                self.error = Some(err);
            }
        }
        self.input = Some(input);
    }

    /// Switch the active renderer using the cached `RenderInput`.
    pub fn switch_renderer(&mut self, id: &str, profile: RenderProfile) {
        self.profile = profile;
        let Some(input) = self.input.as_ref() else {
            return;
        };
        match self.registry.render_with_fallback(input, Some(id), profile) {
            Ok(outcome) => {
                self.outcome = Some(outcome);
                self.error = None;
                self.wrap_enabled = false;
                self.pending_find_sync = self.find_open && !self.find_query.is_empty();
            }
            Err(err) => {
                self.error = Some(err);
            }
        }
    }

    /// Render the complete viewer shell (header, optional find bar, optional
    /// diagnostics banner, active view body, and calm bottom metadata strip).
    pub fn ui(&mut self, ui: &mut egui::Ui) -> Vec<ShellAction> {
        let p = theme::palette(ui);
        let dark = ui.visuals().dark_mode;
        let mut actions: Vec<ShellAction> = Vec::new();

        let Some(input_ref) = self.input.as_ref() else {
            egui::Frame::new()
                .fill(p.panel)
                .stroke(Stroke::new(1.0_f32, p.border))
                .corner_radius(CornerRadius::same(8))
                .inner_margin(Margin::same(16))
                .show(ui, |ui| {
                    ui.set_min_size(ui.available_size());
                    ui.centered_and_justified(|ui| {
                        ui.label(
                            RichText::new("Select a file to inspect.")
                                .size(theme::BODY_TEXT)
                                .color(p.muted),
                        );
                    });
                });
            return actions;
        };

        // Snapshot small metadata values so we avoid borrow conflicts across closures.
        let display_name = input_ref.display_name.clone();
        let path_hover = input_ref
            .path
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| display_name.clone());
        let presentation: FormatPresentation = input_ref.probe.presentation;
        let probe_size = input_ref.probe.size;
        let probe_format_id = input_ref.probe.format_id.clone();
        let probe_confidence: ProbeConfidence = input_ref.probe.confidence;
        let probe_encoding = input_ref.probe.encoding;
        let probe_line_ending = input_ref.probe.line_ending;
        let probe_is_text = input_ref.probe.is_text;

        let mut caps: ViewCapabilities = self
            .outcome
            .as_ref()
            .map(|o| o.view.capabilities())
            .unwrap_or_default();

        // Sync pending find query after a renderer switch.
        if self.pending_find_sync {
            self.pending_find_sync = false;
            if self.find_open && !self.find_query.is_empty() && caps.searchable {
                if let Some(outcome) = self.outcome.as_mut() {
                    outcome
                        .view
                        .on_command(ViewCommand::Find(self.find_query.clone()), ui.ctx());
                }
            }
        }

        // Keyboard shortcuts: Ctrl/Cmd+F to open Find, Esc to close Find.
        let allow_find_shortcut = caps.searchable
            && (matches!(self.profile, RenderProfile::FullDesk)
                || self.find_open
                || ui.ui_contains_pointer());
        if allow_find_shortcut
            && ui
                .ctx()
                .input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::F))
        {
            self.find_open = true;
            self.find_just_opened = true;
        }
        if self.find_open
            && ui
                .ctx()
                .input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
        {
            self.find_open = false;
            if !self.find_query.is_empty() {
                self.find_query.clear();
                if let Some(outcome) = self.outcome.as_mut() {
                    outcome
                        .view
                        .on_command(ViewCommand::Find(String::new()), ui.ctx());
                }
            }
        }

        let now = ui.ctx().input(|i| i.time);
        let is_copied = self.copied_until.is_some_and(|until| now < until);
        if is_copied {
            ui.ctx()
                .request_repaint_after(Duration::from_millis(250));
        }

        let offers_snapshot: Vec<(String, String, String)> = self
            .outcome
            .as_ref()
            .map(|o| {
                o.offers
                    .iter()
                    .map(|offer| (offer.id.clone(), offer.label.clone(), offer.description.clone()))
                    .collect()
            })
            .unwrap_or_default();
        let active_id = self
            .outcome
            .as_ref()
            .map(|o| o.active_id.clone())
            .unwrap_or_default();

        // 1. Single calm header bar
        let mut switch_to: Option<String> = None;
        let mut clicked_crumb: Option<String> = None;
        let mut toggled_find = false;
        let mut toggled_wrap = false;
        let mut clicked_reset_zoom = false;
        let mut clicked_copy = false;

        egui::Frame::new()
            .fill(p.header)
            .stroke(Stroke::new(1.0_f32, p.border))
            .corner_radius(CornerRadius::same(6))
            .inner_margin(Margin::symmetric(10, 6))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(6.0, 4.0);

                    // FormatPresentation pill
                    format_pill(ui, &p, presentation);

                    // Clickable archive breadcrumbs (if any)
                    if !self.breadcrumbs.is_empty() {
                        let last_is_filename = self
                            .breadcrumbs
                            .last()
                            .is_some_and(|last| last == &display_name);
                        let crumb_count = if last_is_filename {
                            self.breadcrumbs.len().saturating_sub(1)
                        } else {
                            self.breadcrumbs.len()
                        };
                        for (idx, crumb) in self.breadcrumbs.iter().take(crumb_count).enumerate() {
                            let btn = egui::Button::new(
                                RichText::new(crumb)
                                    .size(theme::SMALL_TEXT)
                                    .color(p.ink_on(p.muted, p.header)),
                            )
                            .frame(false)
                            .wrap_mode(egui::TextWrapMode::Extend);
                            if ui
                                .add(btn)
                                .on_hover_text(format!("Open {crumb}"))
                                .clicked()
                            {
                                let target = if idx == 0 {
                                    crumb.clone()
                                } else {
                                    self.breadcrumbs[..=idx].join("/")
                                };
                                clicked_crumb = Some(target);
                            }
                            ui.label(RichText::new("/").size(theme::SMALL_TEXT).color(p.muted));
                        }
                    }

                    // Truncating filename (tightly sized to content up to max width)
                    let name_rich = RichText::new(&display_name)
                        .size(theme::BODY_TEXT)
                        .strong()
                        .color(p.text);
                    let name_max_w = (ui.available_width() * 0.42).clamp(110.0, 320.0);
                    let measured_w = egui::WidgetText::from(name_rich.clone())
                        .into_galley(
                            ui,
                            Some(egui::TextWrapMode::Extend),
                            f32::INFINITY,
                            egui::FontSelection::Default,
                        )
                        .size()
                        .x;
                    let name_w = (measured_w + 4.0).min(name_max_w).max(24.0);
                    ui.allocate_ui_with_layout(
                        egui::vec2(name_w, 22.0),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| {
                            ui.add(egui::Label::new(name_rich).truncate())
                                .on_hover_text(&path_hover);
                        },
                    );

                    // Multi-view switcher pills (WCAG AA via p.ink_on)
                    if !offers_snapshot.is_empty() {
                        ui.separator();
                        for (offer_id, offer_label, offer_desc) in &offers_snapshot {
                            let selected = offer_id == &active_id;
                            let fill = if selected {
                                p.accent.gamma_multiply(if dark { 0.22 } else { 0.16 })
                            } else {
                                p.panel
                            };
                            let ink = if selected {
                                p.ink_on(p.accent, fill)
                            } else {
                                p.ink_on(p.muted, fill)
                            };
                            let stroke = if selected {
                                Stroke::new(1.0_f32, p.accent.gamma_multiply(0.55))
                            } else {
                                Stroke::new(1.0_f32, p.border)
                            };
                            let text = if selected {
                                RichText::new(offer_label)
                                    .size(theme::SMALL_TEXT)
                                    .strong()
                                    .color(ink)
                            } else {
                                RichText::new(offer_label)
                                    .size(theme::SMALL_TEXT)
                                    .color(ink)
                            };
                            let resp = ui.add(
                                egui::Button::new(text)
                                    .small()
                                    .fill(fill)
                                    .stroke(stroke)
                                    .corner_radius(CornerRadius::same(6))
                                    .wrap_mode(egui::TextWrapMode::Extend),
                            );
                            let resp = if offer_desc.is_empty() {
                                resp
                            } else {
                                resp.on_hover_text(offer_desc)
                            };
                            if resp.clicked() && !selected {
                                switch_to = Some(offer_id.clone());
                            }
                        }
                    }

                    // Capability-driven right-aligned action buttons
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 5.0;
                        if caps.copyable {
                            let (label, fill, ink, stroke) = if is_copied {
                                let fill = theme::GREEN.gamma_multiply(if dark { 0.20 } else { 0.16 });
                                (
                                    "Copied ✓",
                                    fill,
                                    p.ink_on(theme::GREEN, fill),
                                    Stroke::new(1.0_f32, theme::GREEN.gamma_multiply(0.50)),
                                )
                            } else {
                                (
                                    "Copy",
                                    p.panel,
                                    p.ink_on(p.text, p.panel),
                                    Stroke::new(1.0_f32, p.border),
                                )
                            };
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new(label).size(theme::SMALL_TEXT).color(ink),
                                    )
                                    .small()
                                    .fill(fill)
                                    .stroke(stroke)
                                    .corner_radius(CornerRadius::same(5))
                                    .wrap_mode(egui::TextWrapMode::Extend),
                                )
                                .on_hover_text("Copy view contents to clipboard")
                                .clicked()
                            {
                                clicked_copy = true;
                            }
                        }
                        if caps.zoomable {
                            let fill = p.panel;
                            let ink = p.ink_on(p.text, fill);
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new("Fit").size(theme::SMALL_TEXT).color(ink),
                                    )
                                    .small()
                                    .fill(fill)
                                    .stroke(Stroke::new(1.0_f32, p.border))
                                    .corner_radius(CornerRadius::same(5))
                                    .wrap_mode(egui::TextWrapMode::Extend),
                                )
                                .on_hover_text("Reset zoom to fit")
                                .clicked()
                            {
                                clicked_reset_zoom = true;
                            }
                        }
                        if caps.wrappable {
                            let fill = if self.wrap_enabled {
                                p.accent.gamma_multiply(if dark { 0.22 } else { 0.16 })
                            } else {
                                p.panel
                            };
                            let ink = if self.wrap_enabled {
                                p.ink_on(p.accent, fill)
                            } else {
                                p.ink_on(p.text, fill)
                            };
                            let stroke = if self.wrap_enabled {
                                Stroke::new(1.0_f32, p.accent.gamma_multiply(0.50))
                            } else {
                                Stroke::new(1.0_f32, p.border)
                            };
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new("Wrap").size(theme::SMALL_TEXT).color(ink),
                                    )
                                    .small()
                                    .fill(fill)
                                    .stroke(stroke)
                                    .corner_radius(CornerRadius::same(5))
                                    .wrap_mode(egui::TextWrapMode::Extend),
                                )
                                .on_hover_text("Toggle soft line wrapping")
                                .clicked()
                            {
                                toggled_wrap = true;
                            }
                        }
                        if caps.searchable {
                            let fill = if self.find_open {
                                p.accent.gamma_multiply(if dark { 0.22 } else { 0.16 })
                            } else {
                                p.panel
                            };
                            let ink = if self.find_open {
                                p.ink_on(p.accent, fill)
                            } else {
                                p.ink_on(p.text, fill)
                            };
                            let stroke = if self.find_open {
                                Stroke::new(1.0_f32, p.accent.gamma_multiply(0.50))
                            } else {
                                Stroke::new(1.0_f32, p.border)
                            };
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new("Find").size(theme::SMALL_TEXT).color(ink),
                                    )
                                    .small()
                                    .fill(fill)
                                    .stroke(stroke)
                                    .corner_radius(CornerRadius::same(5))
                                    .wrap_mode(egui::TextWrapMode::Extend),
                                )
                                .on_hover_text("Find in file (Ctrl+F)")
                                .clicked()
                            {
                                toggled_find = true;
                            }
                        }
                    });
                });
            });

        // Apply header interactions immediately so the view reflects them on this frame.
        if let Some(member) = clicked_crumb {
            actions.push(ShellAction::OpenMember { name: member });
        }
        if let Some(target_id) = switch_to {
            self.switch_renderer(&target_id, self.profile);
            actions.push(ShellAction::SwitchRenderer(target_id));
            caps = self
                .outcome
                .as_ref()
                .map(|o| o.view.capabilities())
                .unwrap_or_default();
        }
        if toggled_find {
            self.find_open = !self.find_open;
            if self.find_open {
                self.find_just_opened = true;
            } else if !self.find_query.is_empty() {
                self.find_query.clear();
                if let Some(outcome) = self.outcome.as_mut() {
                    outcome
                        .view
                        .on_command(ViewCommand::Find(String::new()), ui.ctx());
                }
            }
        }
        if toggled_wrap {
            self.wrap_enabled = !self.wrap_enabled;
            if let Some(outcome) = self.outcome.as_mut() {
                outcome.view.on_command(ViewCommand::ToggleWrap, ui.ctx());
            }
        }
        if clicked_reset_zoom {
            if let Some(outcome) = self.outcome.as_mut() {
                outcome.view.on_command(ViewCommand::ResetZoom, ui.ctx());
            }
        }
        if clicked_copy {
            if let Some(outcome) = self.outcome.as_mut() {
                outcome.view.on_command(ViewCommand::Copy, ui.ctx());
            }
            self.copied_until = Some(now + COPIED_FEEDBACK_SECS);
        }

        // 2. Optional collapsible Ctrl+F find bar
        if self.find_open && caps.searchable {
            ui.add_space(4.0);
            let mut query_changed = false;
            let mut close_find = false;
            let find_id = self.id_salt.with("find-input");
            egui::Frame::new()
                .fill(p.panel)
                .stroke(Stroke::new(1.0_f32, p.border))
                .corner_radius(CornerRadius::same(6))
                .inner_margin(Margin::symmetric(10, 5))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Find").size(theme::SMALL_TEXT).color(p.muted));
                        let width = (ui.available_width() - 120.0).clamp(140.0, 320.0);
                        let resp = ui.add(
                            egui::TextEdit::singleline(&mut self.find_query)
                                .id(find_id)
                                .hint_text("Filter or search…")
                                .desired_width(width),
                        );
                        if self.find_just_opened {
                            resp.request_focus();
                            self.find_just_opened = false;
                        }
                        if resp.changed() {
                            query_changed = true;
                        }
                        if !self.find_query.is_empty() && ui.small_button("Clear").clicked() {
                            self.find_query.clear();
                            query_changed = true;
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui
                                .small_button("×")
                                .on_hover_text("Close find bar (Esc)")
                                .clicked()
                            {
                                close_find = true;
                            }
                        });
                    });
                });
            if close_find {
                self.find_open = false;
                if !self.find_query.is_empty() {
                    self.find_query.clear();
                    query_changed = true;
                }
            }
            if query_changed {
                if let Some(outcome) = self.outcome.as_mut() {
                    outcome
                        .view
                        .on_command(ViewCommand::Find(self.find_query.clone()), ui.ctx());
                }
            }
        }

        // 3. Collapsible fallback diagnostics banner
        let fallback_note = self
            .outcome
            .as_ref()
            .and_then(|o| o.fallback_note.clone());
        if let Some(note) = fallback_note {
            ui.add_space(4.0);
            let fill = p.amber.gamma_multiply(if dark { 0.14 } else { 0.12 });
            let ink = p.ink_on(p.amber, fill);
            egui::Frame::new()
                .fill(fill)
                .stroke(Stroke::new(1.0_f32, p.amber.gamma_multiply(0.38)))
                .corner_radius(CornerRadius::same(6))
                .inner_margin(Margin::symmetric(10, 5))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("Fallback view active")
                                .size(theme::SMALL_TEXT)
                                .strong()
                                .color(ink),
                        );
                        let toggle_label = if self.show_diagnostics {
                            "Hide diagnostics ▾"
                        } else {
                            "Show diagnostics ▸"
                        };
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new(toggle_label)
                                        .size(theme::SMALL_TEXT)
                                        .color(ink),
                                )
                                .small()
                                .frame(false),
                            )
                            .clicked()
                        {
                            self.show_diagnostics = !self.show_diagnostics;
                        }
                        if self.show_diagnostics {
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if ui.small_button("Copy details").clicked() {
                                        ui.ctx().copy_text(note.clone());
                                        self.copied_until = Some(now + COPIED_FEEDBACK_SECS);
                                    }
                                },
                            );
                        }
                    });
                    if self.show_diagnostics {
                        ui.add_space(4.0);
                        ui.add(
                            egui::Label::new(
                                RichText::new(&note)
                                    .monospace()
                                    .size(theme::SMALL_TEXT)
                                    .color(p.text),
                            )
                            .wrap(),
                        );
                    }
                });
        }

        ui.add_space(6.0);

        // 4. Active view body filling available space above the calm footer strip
        let avail_h = ui.available_height();
        let body_height = match self.profile {
            RenderProfile::FullDesk if avail_h.is_finite() => {
                (avail_h - FOOTER_RESERVE_PX).max(120.0_f32)
            }
            RenderProfile::InlineBounded { .. } => {
                if avail_h.is_finite() && avail_h >= 160.0 && avail_h <= 720.0 {
                    (avail_h - FOOTER_RESERVE_PX).max(120.0_f32)
                } else {
                    320.0_f32
                }
            }
            _ => 320.0_f32,
        };

        let mut view_actions: Vec<ShellAction> = Vec::new();
        let mut view_chips: Vec<MetadataChip> = Vec::new();
        let body_salt = self.id_salt.with(
            self.outcome
                .as_ref()
                .map(|o| o.active_id.as_str())
                .unwrap_or("none"),
        );

        ui.allocate_ui_with_layout(
            egui::vec2(ui.available_width(), body_height),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                ui.set_min_size(egui::vec2(ui.available_width(), body_height));
                ui.set_max_height(body_height);
                if let Some(outcome) = self.outcome.as_mut() {
                    ui.push_id(body_salt, |ui| {
                        outcome.view.ui(ui, &mut view_actions);
                    });
                    view_chips = outcome.view.metadata_chips();
                } else if let Some(err) = &self.error {
                    egui::Frame::new()
                        .fill(p.panel)
                        .stroke(Stroke::new(1.0_f32, p.border))
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(Margin::same(14))
                        .show(ui, |ui| {
                            ui.set_min_size(ui.available_size());
                            ui.label(
                                RichText::new("Unable to render file")
                                    .strong()
                                    .color(p.ink(theme::ACCENT)),
                            );
                            ui.add_space(4.0);
                            ui.add(egui::Label::new(RichText::new(err).color(p.muted)).wrap());
                        });
                }
            },
        );

        // Handle actions emitted by the active view while still forwarding them to callers.
        let mut deferred_switch: Option<String> = None;
        for action in view_actions {
            match &action {
                ShellAction::CopyText(text) => {
                    ui.ctx().copy_text(text.clone());
                    self.copied_until = Some(now + COPIED_FEEDBACK_SECS);
                }
                ShellAction::SwitchRenderer(id) => {
                    deferred_switch = Some(id.clone());
                }
                _ => {}
            }
            actions.push(action);
        }
        if let Some(target_id) = deferred_switch {
            self.switch_renderer(&target_id, self.profile);
        }

        ui.add_space(4.0);

        // 5. Calm bottom metadata strip
        let mut copy_provenance_sha: Option<String> = None;
        egui::Frame::new()
            .fill(p.header)
            .stroke(Stroke::new(1.0_f32, p.hairline))
            .corner_radius(CornerRadius::same(6))
            .inner_margin(Margin::symmetric(10, 4))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(8.0, 3.0);

                    // Human-formatted byte size
                    ui.label(
                        RichText::new(format_byte_size(probe_size))
                            .monospace()
                            .size(theme::SMALL_TEXT)
                            .color(p.text),
                    );
                    ui.label(RichText::new("·").size(theme::SMALL_TEXT).color(p.muted));

                    // format_id + confidence badge
                    ui.label(
                        RichText::new(&probe_format_id)
                            .monospace()
                            .size(theme::SMALL_TEXT)
                            .color(p.text),
                    );
                    let conf_fill = p.panel;
                    let conf_ink = p.ink_on(p.muted, conf_fill);
                    meta_chip_ui(
                        ui,
                        probe_confidence.short_label(),
                        conf_fill,
                        conf_ink,
                        p.border,
                        Some(probe_confidence.description()),
                    );

                    ui.label(RichText::new("·").size(theme::SMALL_TEXT).color(p.muted));

                    // Encoding / line endings
                    let enc_text = if probe_is_text && probe_line_ending != "—" {
                        format!("{probe_encoding} · {probe_line_ending}")
                    } else {
                        probe_encoding.to_owned()
                    };
                    ui.label(
                        RichText::new(enc_text)
                            .size(theme::SMALL_TEXT)
                            .color(p.muted),
                    );

                    // View-specific metadata chips
                    for chip in &view_chips {
                        let (fill, ink, border) = match chip.tone {
                            Some(tone) => {
                                let fill = tone.gamma_multiply(if dark { 0.14 } else { 0.11 });
                                (fill, p.ink_on(tone, fill), tone.gamma_multiply(0.32))
                            }
                            None => (p.panel, p.ink_on(p.muted, p.panel), p.border),
                        };
                        meta_chip_ui(ui, &chip.label, fill, ink, border, None);
                    }

                    // Optional verified provenance chip (`sha256[:8] · Verified`)
                    if let Some(prov) = &self.provenance {
                        let tone = if prov.verified { theme::GREEN } else { p.amber };
                        let fill = tone.gamma_multiply(if dark { 0.16 } else { 0.12 });
                        let ink = p.ink_on(tone, fill);
                        let status = if prov.verified {
                            "Verified"
                        } else {
                            "Unverified"
                        };
                        let text = match &prov.label {
                            Some(lbl) if !lbl.is_empty() => {
                                format!("{lbl} · {} · {status}", prov.short_hash())
                            }
                            _ => format!("{} · {status}", prov.short_hash()),
                        };
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let resp = ui.add(
                                egui::Button::new(
                                    RichText::new(text)
                                        .monospace()
                                        .size(11.5_f32)
                                        .color(ink),
                                )
                                .small()
                                .fill(fill)
                                .stroke(Stroke::new(0.8_f32, tone.gamma_multiply(0.42)))
                                .corner_radius(CornerRadius::same(5))
                                .wrap_mode(egui::TextWrapMode::Extend),
                            );
                            if resp
                                .on_hover_text(format!("SHA-256: {} (click to copy)", prov.sha256))
                                .clicked()
                            {
                                copy_provenance_sha = Some(prov.sha256.clone());
                            }
                        });
                    }
                });
            });

        if let Some(sha) = copy_provenance_sha {
            ui.ctx().copy_text(sha.clone());
            self.copied_until = Some(now + COPIED_FEEDBACK_SECS);
            actions.push(ShellAction::CopyText(sha));
        }

        actions
    }
}

fn format_pill(ui: &mut egui::Ui, p: &theme::Palette, pres: FormatPresentation) {
    let fill = pres
        .color
        .gamma_multiply(if ui.visuals().dark_mode { 0.16 } else { 0.12 });
    let ink = p.ink_on(pres.color, fill);
    let border = pres.color.gamma_multiply(0.38);
    let resp = egui::Frame::new()
        .fill(fill)
        .stroke(Stroke::new(0.85_f32, border))
        .corner_radius(CornerRadius::same(5))
        .inner_margin(Margin::symmetric(6, 2))
        .show(ui, |ui| {
            ui.add(
                egui::Label::new(
                    RichText::new(pres.tag)
                        .monospace()
                        .size(11.5_f32)
                        .strong()
                        .color(ink),
                )
                .wrap_mode(egui::TextWrapMode::Extend)
                .selectable(false),
            )
        })
        .response;
    resp.on_hover_text(format!("{} · {}", pres.display_name, pres.discipline));
}

fn meta_chip_ui(
    ui: &mut egui::Ui,
    text: &str,
    fill: Color32,
    ink: Color32,
    border: Color32,
    hover: Option<&str>,
) {
    let resp = egui::Frame::new()
        .fill(fill)
        .stroke(Stroke::new(0.75_f32, border))
        .corner_radius(CornerRadius::same(5))
        .inner_margin(Margin::symmetric(5, 1))
        .show(ui, |ui| {
            ui.add(
                egui::Label::new(RichText::new(text).size(11.5_f32).color(ink))
                    .wrap_mode(egui::TextWrapMode::Extend)
                    .selectable(false),
            )
        })
        .response;
    if let Some(tip) = hover {
        resp.on_hover_text(tip);
    }
}

/// Human-formatted byte size (`0 B`, `842 B`, `14.2 KiB`, `3.4 MiB`, `1.2 GiB`).
pub fn format_byte_size(bytes: u64) -> String {
    const KIB: f64 = 1024.0;
    const MIB: f64 = 1024.0 * 1024.0;
    const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
    if bytes < 1024 {
        format!("{bytes} B")
    } else if (bytes as f64) < MIB {
        format!("{:.1} KiB", bytes as f64 / KIB)
    } else if (bytes as f64) < GIB {
        format!("{:.2} MiB", bytes as f64 / MIB)
    } else {
        format!("{:.2} GiB", bytes as f64 / GIB)
    }
}
