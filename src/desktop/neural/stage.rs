//! Persona Studio's single screen. There are no pages: a calm single top bar,
//! the central Stage (personas → doing now → work → outcomes → deliveries), a
//! Focus drawer on the right, an inline Needs-you strip and the unified
//! timeline at the bottom. Every region reads the same `StageModel` and
//! selection only ever changes `Focus`; deep tools open in a floating sheet
//! over the Stage, never instead of it.
use super::*;
pub(super) mod model;
mod canvas;
mod drawer;
mod needs;
pub(super) mod palette;
mod stream;
mod timeline;
pub(super) use model::{Builder, Node, StageModel};

const CORAL: Color32 = Color32::from_rgb(237, 133, 130);
const TOOL_SCRIM_ID: &str = "stage-tool-scrim";
const TOOL_SHEET_ID: &str = "stage-tool-sheet";

/// What the operator is looking at. Persisted in `desktop-layout.json`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum Focus {
    #[default]
    None,
    Persona(String),
    Work(String),
    /// Outcome reference, `outcome:<id>@<revision>`.
    Outcome(String),
    /// Exact delivery edition, `delivery:<id>@<revision>`.
    Delivery(String),
    /// Timeline event sequence.
    Event(i64),
    /// Human request edition, `human_request:<id>@<revision>`.
    Request(String),
}

impl Focus {
    /// Whether the entity this focus references still exists in `model`.
    pub(crate) fn exists(&self, model: &StageModel) -> bool {
        match self {
            Self::None => true,
            Self::Persona(id) => model.persona(id).is_some(),
            Self::Work(id) => model.work(id).is_some(),
            Self::Outcome(r) => model.outcome(r).is_some(),
            Self::Delivery(r) => model.delivery(r).is_some(),
            Self::Event(seq) => model.entry(*seq).is_some(),
            Self::Request(r) => model
                .need(r)
                .is_some_and(|n| n.kind == model::NeedKind::Request),
        }
    }
    /// The Stage node this focus highlights.
    pub(crate) fn node(&self, model: &StageModel) -> Option<Node> {
        match self {
            Self::None => None,
            Self::Persona(id) => Some(Node::Persona(id.clone())),
            Self::Work(id) => Some(Node::Work(id.clone())),
            Self::Outcome(r) => Some(Node::Outcome(r.clone())),
            Self::Delivery(r) => Some(Node::Delivery(r.clone())),
            Self::Event(seq) => model.entry(*seq).map(|e| {
                if model.persona(&e.actor).is_some() {
                    Node::Persona(e.actor.clone())
                } else {
                    Node::Work(e.work.clone())
                }
            }),
            Self::Request(r) => model.need(r).and_then(|n| n.work.clone()).map(Node::Work),
        }
    }
    /// The work this focus belongs to, if any.
    pub(crate) fn work<'a>(&'a self, model: &'a StageModel) -> Option<&'a str> {
        match self {
            Self::None => None,
            Self::Persona(id) => model.persona(id).and_then(|p| p.work.as_deref()),
            Self::Work(id) => Some(id),
            Self::Outcome(r) => model.outcome(r).map(|o| o.work.as_str()),
            Self::Delivery(r) => model.delivery(r).map(|d| d.work.as_str()),
            Self::Event(seq) => model.entry(*seq).map(|e| e.work.as_str()),
            Self::Request(r) => model.need(r).and_then(|n| n.work.as_deref()),
        }
    }
}

/// Deep tools. They open in one floating sheet over the Stage for the current
/// focus; closing it returns to exactly the same Stage and Focus.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tool {
    /// Live board of one work: stream, brief & files, journal, status, composer.
    Activity,
    /// Delivery desk for the focused edition: preview, checks, accept/return.
    Delivery,
    /// Persona profile: packages, briefs, images, files, connections.
    Profile,
    /// Human request detail and response.
    Inbox,
    Responsibilities,
    Agreements,
    Artifacts,
    Character,
    Atlas,
    Usage,
}

impl Tool {
    pub(crate) fn title(self) -> &'static str {
        match self {
            Self::Activity => "Activity board",
            Self::Delivery => "Delivery desk",
            Self::Profile => "Persona profile",
            Self::Inbox => "Request",
            Self::Responsibilities => "Responsibilities",
            Self::Agreements => "Agreement book",
            Self::Artifacts => "Files",
            Self::Character => "Character Lab",
            Self::Atlas => "Character Atlas",
            Self::Usage => "LLM API Tracker",
        }
    }
}

/// Intents the regions emit; `App` executes them after painting.
#[derive(Clone, Debug)]
pub(crate) enum Action {
    /// Open a deep tool for the current focus.
    OpenTool(Tool),
    /// Open an asset/record reference in the file sheet.
    OpenResource(String),
    /// Start following the workspace.
    Run,
    /// Ask the active run to finish.
    FinishRun,
    /// Pause global scheduling.
    Pause,
    /// Pause scheduling for one persona (`persona:<id>`).
    PausePersona(String),
    /// Re-enable a paused control scope (`global`, `persona:<id>`, …).
    Enable(String),
    /// Review waiting/stopped personas and request fresh decisions.
    ResumeAll,
    /// Review waiting/stopped personas for a specific work.
    ResumeWork(String),
    /// Open single-persona resume dialog for the current selection.
    ResumePersona,
    /// Open single-persona resume dialog for a specific work and persona.
    ResumePersonaIn { work: String, persona: String },
    NewBrief,
    /// Amend the active work's current brief.
    AmendBrief,
    NewConversation,
    NewPersona,
    /// Address a persona in a work's live composer sheet.
    Message { work: String, persona: String },
    /// Send a direct message to a persona inline from the Stage drawer.
    SendMessage { work: String, persona: String, text: String },
    /// Accept or return a delivery inline from the Stage drawer.
    ReviewDelivery { delivery: String, brief: String, reject: bool, reason: String },
    /// Respond to a human request inline from the Stage drawer.
    RespondRequest { request: String, note: String },
    /// Scope the Stage view to one work (`Some(work_id)`) or all works (`None`).
    SetScope(Option<String>),
    /// Filter Stage deliveries to those awaiting review.
    FilterDeliveriesReview,
    /// Full-text workspace search (⌘F).
    Find,
    Settings,
    Library,
    FileViewer,
    CommandBench,
    OpenRelationships,
    OperatorDesk,
    ToggleTheme,
    ToggleDrawer,
    Palette,
    ToggleMindStream,
    OpenMindStream,
    OpenDockMode(stream::DockMode),
    ToggleDeltaStage,
    InspectFlowRelay { relay_id: u64, expand: bool },
    ToggleFlowStage,
    OpenCommandReceipt(String),
    /// Open the rejected response record inspector for a `decision_rejected` event sequence.
    OpenRejection(i64),
    RequestFlowDetail(crate::desktop::flow::FlowDetailKey),
    LoadOlderFlow,
}

#[derive(Default)]
pub(crate) struct Actions(Vec<Action>);

impl Actions {
    pub(crate) fn push(&mut self, action: Action) {
        self.0.push(action);
    }
}

/// Read-only context every region paints from.
pub(crate) struct View<'a> {
    pub model: &'a StageModel,
    pub flow: &'a crate::desktop::flow::FlowLedger,
    pub flow_details: &'a crate::desktop::flow::FlowDetailCache,
    pub busy: bool,
    pub dialog_open: bool,
    pub overlay_open: bool,
    pub scope_work: Option<&'a str>,
    pub root: &'a std::path::Path,
}

impl View<'_> {
    pub(crate) fn paint_sigil(&self, ui: &Ui, rect: egui::Rect, id: &str) {
        if !ui.is_rect_visible(rect) {
            return;
        }
        let (spec, color) = self
            .model
            .persona(id)
            .map(|p| (p.sigil, p.color))
            .unwrap_or_else(|| (design::PersonaSigilSpec::seeded(id), persona_color(id)));
        design::persona_sigil(ui, rect, self.model.label(id), color, &spec);
    }
    pub(crate) fn color(&self, id: &str) -> Color32 {
        self.model
            .persona(id)
            .map(|p| p.color)
            .unwrap_or_else(|| persona_color(id))
    }
    /// Highlight set for the current focus (empty = nothing dimmed).
    pub(crate) fn lit(&self, focus: &Focus) -> BTreeSet<Node> {
        focus.node(self.model).map(|n| self.model.neighbors(&n)).unwrap_or_default()
    }
}

#[derive(Default)]
pub(crate) struct Stage {
    pub model: Arc<StageModel>,
    usage_sigils: BTreeMap<String, design::PersonaSigilSpec>,
    usage_sigils_generation: u64,
    usage_sigils_work: Option<String>,
    pub scope_work: Option<String>,
    pub(super) sheet_maximized: bool,
    pub(super) drawer_collapsed: bool,
    sheet_restore_rect: Option<egui::Rect>,
    sheet_restore_pending: bool,
    pub(super) artifacts_sidebar_open: bool,
    pub(super) artifacts_sidebar_init: bool,
    last_sheet_tool: Option<Tool>,
    pub canvas: canvas::State,
    pub(crate) delta_view: canvas::StageDeltaView,
    dock_size_before_delta_expand: Option<stream::DockSize>,
    last_delta_expanded: bool,
    pub drawer: drawer::State,
    pub palette: palette::State,
    pub timeline: timeline::State,
    pub stream: stream::StreamMonitorState,
}

impl Stage {
    /// Auto-compact the bottom dock to `Ticker` (34px) when the in-place Visual Delta
    /// Stage expands (`false -> true`), and restore the prior dock size when collapsing
    /// (`true -> false`) unless the operator manually expanded the dock in the meantime.
    fn sync_dock_for_delta_expand(
        &mut self,
        ctx: &egui::Context,
        dock_size_override_on_expand: Option<stream::DockSize>,
    ) {
        let expanded = self.delta_view.expanded;
        if expanded && !self.last_delta_expanded {
            let prev = dock_size_override_on_expand.unwrap_or(self.stream.size);
            if prev != stream::DockSize::Ticker {
                self.dock_size_before_delta_expand = Some(prev);
            }
            if self.stream.size != stream::DockSize::Ticker {
                self.stream.set_size(stream::DockSize::Ticker);
                ctx.request_repaint();
            }
        } else if !expanded && self.last_delta_expanded {
            if let Some(prev) = self.dock_size_before_delta_expand.take() {
                if self.stream.size == stream::DockSize::Ticker {
                    self.stream.set_size(prev);
                    ctx.request_repaint();
                }
            }
        } else if expanded && self.stream.size != stream::DockSize::Ticker {
            // Operator manually expanded the dock while the Visual Delta Stage was open;
            // keep their manual dock posture when collapsing later.
            self.dock_size_before_delta_expand = None;
        }
        self.last_delta_expanded = expanded;
    }
}

impl App {
    /// The whole window, every frame.
    pub(super) fn stage_shell(&mut self, ctx: &egui::Context) {
        self.stage.sync_dock_for_delta_expand(ctx, None);
        let focused_work = self
            .focus
            .work(&self.stage.model)
            .map(ToOwned::to_owned)
            .or_else(|| self.stage.scope_work.clone())
            .or_else(|| (!self.work.is_empty()).then(|| self.work.clone()));
        self.llm_tracker
            .set_context(Some(&self.root), focused_work.as_deref());
        let tracker_live = self.stage.model.pulse.live > 0 || self.running;
        if self
            .llm_tracker
            .poll(tracker_live, self.tool == Some(Tool::Usage))
        {
            ctx.request_repaint();
        }
        let mut actions = Actions::default();
        if !self.snapshot.status.is_null()
            && self.dialog.is_none()
            && ctx.input_mut(|i| i.consume_shortcut(&palette::SHORTCUT))
        {
            actions.push(Action::Palette);
        }
        if self.dialog.is_none()
            && self.can_dismiss_tool_sheet(ctx)
            && !ctx.wants_keyboard_input()
        {
            if self.tool.is_some() {
                if !(self.tool == Some(Tool::Artifacts)
                    && (self.viewer.find_is_open() || self.files.find_is_open()))
                    && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
                {
                    self.close_tool_sheet(ctx);
                }
            } else if self.stage.stream.size == stream::DockSize::Expanded
                && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
            {
                self.stage.stream.set_size(stream::DockSize::Docked);
                ctx.request_repaint();
            } else if self.stage.delta_view.expanded
                && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
            {
                self.stage.delta_view.collapse();
                ctx.request_repaint();
            } else if self.focus != Focus::None
                && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
            {
                self.set_focus(Focus::None);
                ctx.request_repaint();
            }
        }
        self.stage.sync_dock_for_delta_expand(ctx, None);
        if self.tool.is_none() {
            self.responsibilities.clear_return();
            if self.rejection.is_some() {
                egui::Area::new(egui::Id::new("stage-return-cleanup"))
                    .order(egui::Order::Background)
                    .fixed_pos(egui::Pos2::ZERO)
                    .interactable(false)
                    .show(ctx, |ui| {
                        self.rejection_return(ui);
                    });
            }
        }
        if !self.snapshot.status.is_null() {
            if self
                .stage
                .scope_work
                .as_deref()
                .is_some_and(|w| self.stage.model.work(w).is_none())
            {
                self.stage.scope_work = None;
            }
            let awaiting_event_backfill = matches!(
                self.focus,
                Focus::Event(seq)
                    if !self.stage.model.hydration.events_complete
                        && seq < self.stage.model.hydration.oldest_loaded_seq
            );
            if !awaiting_event_backfill && !self.focus.exists(&self.stage.model) {
                self.focus = Focus::None;
            }
            let ui_now = ctx.input(|i| i.time);
            self.stage.stream.record_sample(&self.stage.model, ui_now);
        }
        self.stage_top_bar(ctx, &mut actions);
        if self.snapshot.status.is_null() {
            if self.stage.usage_sigils_work.is_some() {
                self.stage.usage_sigils.clear();
                self.stage.usage_sigils_work = None;
            }
            self.stage_loading_panel(ctx, &mut actions);
            self.apply_stage_actions(ctx, actions);
            return;
        }
        let model = self.stage.model.clone();
        let scope_work = self.stage.scope_work.clone();
        let dialog_open = self.dialog.is_some();
        let overlay_open = dialog_open
            || self.tool.is_some()
            || self.stage.palette.open
            || self.workspace_find.open
            || self.command_bench.open
            || self.print_preview.is_some()
            || self.export_dialog.is_some()
            || self.intake.is_some()
            || self.finding_notice.is_some()
            || self.role_receipts.is_some()
            || self.rejection.is_some()
            || self.requested_activities.is_open()
            || ctx.memory(|m| m.top_modal_layer().is_some());
        let view = View {
            model: &model,
            flow: &self.flow_ledger,
            flow_details: &self.flow_details,
            busy: self.busy,
            dialog_open,
            overlay_open,
            scope_work: scope_work.as_deref(),
            root: &self.root,
        };
        let before = self.focus.clone();
        let mut focus = self.focus.clone();
        let p = theme::Palette::new(self.layout.dark);
        let viewport_w = ctx.content_rect().width().max(320.0_f32);
        let delta_rev_before_drawer = self.stage.delta_view.selected_rev_id;
        if self.stage.drawer_collapsed {
            let rail = egui::SidePanel::right("stage-drawer-rail")
                .resizable(false)
                .exact_width(28.0_f32)
                .show_separator_line(false)
                .frame(
                    egui::Frame::new()
                        .fill(p.panel)
                        .inner_margin(egui::Margin::symmetric(3, 10)),
                )
                .show(ctx, |ui| {
                    ui.vertical_centered(|ui| {
                        ui.spacing_mut().item_spacing.y = 8.0_f32;
                        let expand_btn = egui::Button::new(
                            RichText::new("‹").size(15.0_f32).strong().color(p.muted),
                        )
                        .fill(p.field)
                        .stroke(Stroke::new(0.8_f32, p.border))
                        .corner_radius(6)
                        .min_size(egui::vec2(22.0_f32, 24.0_f32));
                        if ui
                            .add(expand_btn)
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .on_hover_text("Expand focus drawer")
                            .clicked()
                        {
                            actions.push(Action::ToggleDrawer);
                        }
                        if focus != Focus::None {
                            let (pip, _) = ui.allocate_exact_size(
                                egui::vec2(8.0_f32, 8.0_f32),
                                egui::Sense::hover(),
                            );
                            ui.painter().circle_filled(pip.center(), 3.2_f32, p.ink(p.accent));
                        }
                    });
                });
            let rr = rail.response.rect;
            ctx.layer_painter(rail.response.layer_id).line_segment(
                [
                    egui::pos2(rr.left() + 0.5_f32, rr.top()),
                    egui::pos2(rr.left() + 0.5_f32, rr.bottom()),
                ],
                Stroke::new(1.0_f32, p.border),
            );
        } else {
            let drawer_max = if viewport_w < 1180.0_f32 {
                (viewport_w * 0.28_f32).clamp(244.0_f32, 286.0_f32)
            } else {
                (viewport_w * 0.42_f32).clamp(300.0_f32, 560.0_f32)
            };
            let drawer_min = if viewport_w < 1180.0_f32 {
                236.0_f32.min(drawer_max)
            } else {
                300.0_f32.min(drawer_max)
            };
            let drawer_default =
                (viewport_w * 0.27_f32).clamp(drawer_min, drawer_max.min(390.0_f32));
            let drawer_pad_x = if viewport_w < 1180.0_f32 { 11 } else { 16 };
            let drawer_panel = egui::SidePanel::right("stage-drawer")
                .resizable(true)
                .show_separator_line(false)
                .default_width(drawer_default)
                .width_range(drawer_min..=drawer_max)
                .frame(
                    egui::Frame::new()
                        .fill(p.panel)
                        .inner_margin(egui::Margin::symmetric(drawer_pad_x, 12)),
                )
                .show(ctx, |ui| {
                    drawer::show(
                        ui,
                        &view,
                        &mut self.stage.drawer,
                        &self.stage.stream,
                        &self.delta_ledger,
                        &mut self.delta_service,
                        &mut self.stage.delta_view,
                        &mut focus,
                        &mut actions,
                    )
                });
            let dr = drawer_panel.response.rect;
            ctx.layer_painter(drawer_panel.response.layer_id).line_segment(
                [
                    egui::pos2(dr.left() + 0.5_f32, dr.top()),
                    egui::pos2(dr.left() + 0.5_f32, dr.bottom()),
                ],
                Stroke::new(1.0_f32, p.border),
            );
        }
        self.stage.sync_dock_for_delta_expand(ctx, None);
        if self.stage.delta_view.expanded
            && self.stage.delta_view.selected_rev_id != delta_rev_before_drawer
            && self.stage.stream.size == stream::DockSize::Expanded
        {
            self.stage.stream.set_size(stream::DockSize::Docked);
        }

        let dock_size_before = self.stage.stream.size;
        if self.stage.stream.size == stream::DockSize::Expanded {
            needs::show(ctx, &view, &mut focus, &mut actions);
            let dock_out = stream::show_live_dock(
                ctx,
                true,
                &view,
                &mut self.stage.stream,
                &mut self.stage.timeline,
                &self.delta_ledger,
                &mut self.delta_service,
                self.stage.delta_view.selected_rev_id,
                &mut focus,
                &mut actions,
            );
            apply_dock_output(
                ctx,
                &dock_out,
                &self.delta_ledger,
                &mut self.stage.stream,
                &mut self.stage.delta_view,
            );
            self.stage.sync_dock_for_delta_expand(
                ctx,
                dock_out.open_delta_on_stage.is_some().then_some(dock_size_before),
            );
        } else {
            let out = stream::show_live_dock(
                ctx,
                false,
                &view,
                &mut self.stage.stream,
                &mut self.stage.timeline,
                &self.delta_ledger,
                &mut self.delta_service,
                self.stage.delta_view.selected_rev_id,
                &mut focus,
                &mut actions,
            );
            apply_dock_output(
                ctx,
                &out,
                &self.delta_ledger,
                &mut self.stage.stream,
                &mut self.stage.delta_view,
            );
            self.stage.sync_dock_for_delta_expand(
                ctx,
                out.open_delta_on_stage.is_some().then_some(dock_size_before),
            );
            needs::show(ctx, &view, &mut focus, &mut actions);
            egui::CentralPanel::default()
                .frame(egui::Frame::new().fill(p.canvas).inner_margin(egui::Margin::symmetric(12, 10)))
                .show(ctx, |ui| {
                    canvas::show(
                        ui,
                        &view,
                        &mut self.stage.canvas,
                        &self.stage.stream,
                        &self.delta_ledger,
                        &mut self.delta_service,
                        &mut self.stage.delta_view,
                        &mut focus,
                        &mut actions,
                    )
                });
            self.stage.sync_dock_for_delta_expand(ctx, None);
        }
        if self.stage.stream.size != dock_size_before {
            ctx.request_repaint();
        }
        let palette_focused =
            palette::show(ctx, &view, &mut self.stage.palette, &mut focus, &mut actions);
        if focus != before {
            if focus != Focus::None && self.stage.drawer_collapsed {
                self.stage.drawer_collapsed = false;
            }
            self.set_focus(focus);
        }
        if palette_focused && self.tool.is_some() {
            self.close_tool_sheet(ctx);
        }
        self.apply_stage_actions(ctx, actions);
        // Single Stage repaint coordinator (active animations only; delta playback schedules its own step timer; strict 0.0 Hz idle).
        let ui_now = ctx.input(|i| i.time);
        if self.stage.stream.is_animating(&self.stage.model, ui_now) {
            ctx.request_repaint_after(design::calm_animation_interval(33));
        }
        self.tool_sheet(ctx);
    }

    /// Centered editorial card shown while workspace data is loading or unavailable.
    fn stage_loading_panel(&mut self, ctx: &egui::Context, actions: &mut Actions) {
        let dark = self.layout.dark;
        let p = theme::Palette::new(dark);
        let error = self.error.clone();
        let ws_name = workspace_name(&self.root);
        let mut retry = false;

        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(p.canvas).inner_margin(24))
            .show(ctx, |ui| {
                let avail = ui.available_rect_before_wrap();
                let card_w = avail.width().min(420.0_f32).max(1.0_f32);
                let has_error = error.is_some();
                let height_id = egui::Id::new(("stage-loading-card-h", has_error, card_w as i32));
                let fallback_h = if has_error { 192.0_f32 } else { 124.0_f32 };
                let prev_h = ctx
                    .data(|d| d.get_temp::<f32>(height_id))
                    .unwrap_or(fallback_h);
                let top_pad = ((avail.height() - prev_h) * 0.5_f32).max(0.0_f32);
                let left_pad = ((avail.width() - card_w) * 0.5_f32).max(0.0_f32);
                let card_rect = egui::Rect::from_min_max(
                    egui::pos2(avail.left() + left_pad, avail.top() + top_pad),
                    egui::pos2(
                        avail.left() + left_pad + card_w,
                        avail.bottom().max(avail.top() + top_pad + 1.0_f32),
                    ),
                );
                let inner_w = (card_w - 48.0_f32).max(1.0_f32);
                let card = ui.scope_builder(
                    egui::UiBuilder::new()
                        .id_salt("stage-loading-card")
                        .max_rect(card_rect),
                    |ui| {
                        egui::Frame::new()
                            .fill(p.panel)
                            .stroke(Stroke::new(1.0_f32, p.border))
                            .corner_radius(egui::CornerRadius::same(12))
                            .shadow(widgets::folio_shadow(dark))
                            .inner_margin(egui::Margin::symmetric(24, 22))
                            .show(ui, |ui| {
                                ui.set_width(inner_w);
                                if let Some(err) = error.as_deref() {
                                    ui.vertical(|ui| {
                                        ui.spacing_mut().item_spacing.y = 8.0_f32;
                                        ui.label(
                                            RichText::new("WORKSPACE UNAVAILABLE")
                                                .monospace()
                                                .size(10.0_f32)
                                                .extra_letter_spacing(1.2_f32)
                                                .color(p.ink(CORAL)),
                                        );
                                        ui.label(
                                            RichText::new("Workspace data unavailable")
                                                .size(19.0_f32)
                                                .strong()
                                                .color(p.text),
                                        );
                                        if !ws_name.is_empty() {
                                            ui.label(
                                                RichText::new(&ws_name)
                                                    .monospace()
                                                    .size(11.5_f32)
                                                    .color(p.muted),
                                            );
                                        }
                                        ui.add_space(2.0_f32);
                                        egui::Frame::new()
                                            .fill(p.field)
                                            .stroke(Stroke::new(0.8_f32, p.border))
                                            .corner_radius(egui::CornerRadius::same(8))
                                            .inner_margin(egui::Margin::symmetric(12, 10))
                                            .show(ui, |ui| {
                                                ui.set_width(ui.available_width());
                                                egui::ScrollArea::vertical()
                                                    .id_salt("stage-loading-error-body")
                                                    .auto_shrink([false, true])
                                                    .max_height((avail.height() - 220.0_f32).max(72.0_f32))
                                                    .show(ui, |ui| {
                                                        ui.add(
                                                            egui::Label::new(
                                                                RichText::new(err)
                                                                    .size(12.5_f32)
                                                                    .color(ui.visuals().error_fg_color),
                                                            )
                                                            .wrap(),
                                                        );
                                                    });
                                            });
                                        ui.add_space(4.0_f32);
                                        ui.horizontal(|ui| {
                                            ui.spacing_mut().item_spacing.x = 8.0_f32;
                                            if ui
                                                .add(theme::primary("Retry"))
                                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                                .on_hover_text("Reconnect to workspace data")
                                                .clicked()
                                            {
                                                retry = true;
                                            }
                                            if ui
                                                .add(
                                                    egui::Button::new("Switch workspace")
                                                        .wrap_mode(egui::TextWrapMode::Extend),
                                                )
                                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                                .on_hover_text("Open workspace library")
                                                .clicked()
                                            {
                                                actions.push(Action::Library);
                                            }
                                        });
                                    });
                                } else {
                                    ui.vertical_centered(|ui| {
                                        ui.spacing_mut().item_spacing.y = 8.0_f32;
                                        let (spin_rect, _) = ui.allocate_exact_size(
                                            egui::Vec2::splat(22.0_f32),
                                            egui::Sense::hover(),
                                        );
                                        design::calm_spinner(ui, spin_rect, p.accent);
                                        ui.add_space(2.0_f32);
                                        ui.label(
                                            RichText::new("Opening workspace…")
                                                .size(18.0_f32)
                                                .strong()
                                                .color(p.text),
                                        );
                                        if !ws_name.is_empty() {
                                            ui.label(
                                                RichText::new(&ws_name)
                                                    .monospace()
                                                    .size(12.0_f32)
                                                    .color(p.muted),
                                            );
                                        }
                                    });
                                }
                            })
                    },
                );
                let actual_h = card.inner.response.rect.height();
                let _ = design::update_layout_height_bounded(ctx, height_id, actual_h);
                ui.expand_to_include_rect(avail);
            });

        if retry {
            self.error = None;
            self.notice.clear();
            self.polling = true;
            self.stop_monitor();
            self.poll(ctx);
            ctx.request_repaint();
        }
    }

    /// Monogram · Workspace · [Scope] | Ensemble Pulse · Transport · [Route/Tracker] | ⌘K · + Brief · Theme.
    fn stage_top_bar(&mut self, ctx: &egui::Context, actions: &mut Actions) {
        let dark = self.layout.dark;
        let p = theme::Palette::new(dark);
        let viewport_w = ctx.content_rect().width().max(320.0_f32);
        let ready = !self.snapshot.status.is_null();
        let disabled_tip = if self.error.is_some() {
            "Workspace data unavailable."
        } else {
            "Waiting for workspace data…"
        };
        let bar = egui::TopBottomPanel::top("stage-top")
            .exact_height(42.0_f32)
            .show_separator_line(false)
            .frame(egui::Frame::new().fill(p.panel).inner_margin(egui::Margin::symmetric(12, 6)))
            .show(ctx, |ui| {
                // Measure & paint right-side controls FIRST so left-side pills stay strictly
                // inside the exact remaining width budget (mathematically zero collision).
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 7.0_f32;
                    if paint_theme_icon_button(ui, dark, p) {
                        actions.push(Action::ToggleTheme);
                    }
                    if ui
                        .add_enabled(ready, theme::primary("+ Brief"))
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text("Give the personas new work")
                        .on_disabled_hover_text(disabled_tip)
                        .clicked()
                    {
                        actions.push(Action::NewBrief);
                    }
                    let shortcut = ctx.format_shortcut(&palette::SHORTCUT);
                    if paint_command_pill(ui, &shortcut, viewport_w, ready, disabled_tip, p) {
                        actions.push(Action::Palette);
                    }

                    let left_w = (ui.available_width() - 4.0_f32).max(0.0_f32);
                    if left_w < 16.0_f32 {
                        return;
                    }
                    ui.allocate_ui_with_layout(
                        egui::vec2(left_w, ui.available_height()),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| {
                            ui.set_clip_rect(ui.clip_rect().intersect(ui.max_rect()));
                            ui.spacing_mut().item_spacing.x = if viewport_w < 960.0_f32 {
                                6.0_f32
                            } else {
                                8.0_f32
                            };
                            paint_studio_monogram(ui, p);
                            let name = workspace_name(&self.root);
                            let ws_char_cap = if viewport_w < 860.0_f32 {
                                10
                            } else if viewport_w < 1100.0_f32 {
                                15
                            } else {
                                28
                            };
                            let ws_display = model::clip(&name, ws_char_cap);
                            let ws_btn = egui::Button::new(
                                RichText::new(format!("{ws_display} ▾"))
                                    .strong()
                                    .size(if viewport_w < 900.0_f32 { 13.0_f32 } else { 14.0_f32 })
                                    .color(p.text),
                            )
                            .frame(false)
                            .wrap_mode(egui::TextWrapMode::Extend);
                            if ui
                                .add(ws_btn)
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .on_hover_text(format!("Switch workspace ({name})"))
                                .clicked()
                            {
                                actions.push(Action::Library);
                            }

                            if ready {
                                let model = &self.stage.model;
                                // Conditional work scope switcher (only when multiple works exist).
                                if model.works.len() > 1 && ui.available_width() >= 92.0_f32 {
                                    let scoped = self.stage.scope_work.as_deref();
                                    let scope_label = match scoped {
                                        Some(id) => format!(
                                            "{} ▾",
                                            model::clip(
                                                model.work_title(id),
                                                if viewport_w < 1100.0_f32 { 11 } else { 22 },
                                            )
                                        ),
                                        None if viewport_w < 1100.0_f32 => {
                                            format!("All ({}) ▾", model.works.len())
                                        }
                                        None => format!("All works ({}) ▾", model.works.len()),
                                    };
                                    let (scope_fill, scope_ink, scope_stroke) = if scoped.is_some()
                                    {
                                        let fill = p.panel.lerp_to_gamma(
                                            p.accent,
                                            if dark { 0.14_f32 } else { 0.09_f32 },
                                        );
                                        (fill, p.ink_on(p.accent, fill), p.border_for(p.accent))
                                    } else {
                                        (p.field, p.muted, p.border)
                                    };
                                    ui.scope(|ui| {
                                        let v = &mut ui.visuals_mut().widgets;
                                        v.inactive.weak_bg_fill = scope_fill;
                                        v.inactive.bg_fill = scope_fill;
                                        v.inactive.bg_stroke = Stroke::new(0.8_f32, scope_stroke);
                                        v.inactive.corner_radius = egui::CornerRadius::same(10);
                                        v.hovered.corner_radius = egui::CornerRadius::same(10);
                                        v.open.corner_radius = egui::CornerRadius::same(10);
                                        ui.spacing_mut().button_padding =
                                            egui::vec2(8.0_f32, 3.0_f32);
                                        ui.menu_button(
                                            RichText::new(scope_label)
                                                .size(11.5_f32)
                                                .color(scope_ink),
                                            |ui| {
                                                ui.set_min_width(220.0_f32);
                                                let all_prefix =
                                                    if scoped.is_none() { "✓ " } else { "   " };
                                                if ui
                                                    .button(format!(
                                                        "{all_prefix}All works ({})",
                                                        model.works.len()
                                                    ))
                                                    .clicked()
                                                {
                                                    actions.push(Action::SetScope(None));
                                                    ui.close();
                                                }
                                                ui.separator();
                                                egui::ScrollArea::vertical()
                                                    .max_height(280.0_f32)
                                                    .show(ui, |ui| {
                                                        for w in &model.works {
                                                            let active =
                                                                scoped == Some(w.id.as_str());
                                                            let prefix =
                                                                if active { "✓ " } else { "   " };
                                                            let suffix = if w.is_open() {
                                                                ""
                                                            } else {
                                                                " · dissolved"
                                                            };
                                                            let title = format!(
                                                                "{prefix}{}{suffix}",
                                                                model::clip(&w.title, 38)
                                                            );
                                                            if ui
                                                                .button(title)
                                                                .on_hover_text(&w.need)
                                                                .clicked()
                                                            {
                                                                actions.push(Action::SetScope(
                                                                    Some(w.id.clone()),
                                                                ));
                                                                ui.close();
                                                            }
                                                        }
                                                    });
                                            },
                                        );
                                    });
                                }

                                top_bar_divider(ui, p);

                                // Unified sculptural interactive Ensemble Pulse Ribbon
                                // (merges Pulse status + proportional state bar + live/delta stream toggle).
                                let tracker_summary = &self.llm_tracker.workspace_summary;
                                let tuck_tracker_in_pulse = viewport_w < 940.0_f32;
                                let tucked_tracker_note = tuck_tracker_in_pulse.then(|| {
                                    if tracker_summary.active_quota_alert.is_some() {
                                        format!(
                                            "LLM Tracker: Quota 429 · {} tokens",
                                            number(tracker_summary.total_tokens)
                                        )
                                    } else if tracker_summary.has_data {
                                        format!(
                                            "LLM Tracker: {} tokens · {} calls",
                                            number(tracker_summary.total_tokens),
                                            number(tracker_summary.calls)
                                        )
                                    } else {
                                        "LLM Tracker: 0 tokens logged".to_owned()
                                    }
                                });
                                let show_ribbon_metrics =
                                    viewport_w >= 1180.0_f32 && ui.available_width() >= 240.0_f32;
                                if paint_ensemble_pulse_ribbon(
                                    ui,
                                    model,
                                    self.running,
                                    &self.stage.stream,
                                    self.delta_ledger.revisions.len(),
                                    show_ribbon_metrics,
                                    tucked_tracker_note.as_deref(),
                                    p,
                                    dark,
                                ) {
                                    actions.push(Action::ToggleMindStream);
                                }

                                // ONE smart primary transport button next to the Ensemble Pulse ribbon.
                                let pulse = &model.pulse;
                                let has_open_work = model.works.iter().any(|w| w.is_open());
                                if ui.available_width() >= 52.0_f32 {
                                    if pulse.paused > 0 {
                                        let scope = model
                                            .needs
                                            .iter()
                                            .find(|n| {
                                                n.kind == model::NeedKind::Paused
                                                    && n.reference == "global"
                                            })
                                            .or_else(|| {
                                                model.needs.iter().find(|n| {
                                                    n.kind == model::NeedKind::Paused
                                                })
                                            })
                                            .map(|n| n.reference.clone())
                                            .unwrap_or_else(|| "global".to_owned());
                                        let btn = transport_button("Resume", CORAL, p, dark);
                                        if ui
                                            .add_enabled(!self.busy, btn)
                                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                                            .on_hover_text(format!(
                                                "Re-enable scheduling for {scope}"
                                            ))
                                            .clicked()
                                        {
                                            actions.push(Action::Enable(scope));
                                        }
                                    } else if (pulse.runner || self.running)
                                        && (pulse.live > 0 || pulse.ready > 0)
                                    {
                                        let label = if pulse.finishing {
                                            "Finishing…"
                                        } else {
                                            "Pause"
                                        };
                                        let btn = transport_button(
                                            label,
                                            if pulse.finishing { p.muted } else { CORAL },
                                            p,
                                            dark,
                                        );
                                        if ui
                                            .add_enabled(!self.busy && !pulse.finishing, btn)
                                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                                            .on_hover_text(
                                                "Pause scheduling. Calls already in flight settle.",
                                            )
                                            .clicked()
                                        {
                                            actions.push(Action::Pause);
                                        }
                                    } else if pulse.ready > 0
                                        && has_open_work
                                        && self.can_start_run()
                                    {
                                        let btn = transport_button("Run", TEAL, p, dark);
                                        if ui
                                            .add(btn)
                                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                                            .on_hover_text("Start following the workspace")
                                            .clicked()
                                        {
                                            actions.push(Action::Run);
                                        }
                                    } else if pulse.waiting > 0 || pulse.stopped > 0 {
                                        let wake_lbl = if viewport_w < 1040.0_f32
                                            || ui.available_width() < 120.0_f32
                                        {
                                            "Wake"
                                        } else {
                                            "Wake / Resume"
                                        };
                                        let btn = transport_button(wake_lbl, p.amber, p, dark);
                                        if ui
                                            .add_enabled(!self.busy, btn)
                                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                                            .on_hover_text(
                                                "Review waiting or stopped personas and request fresh decisions",
                                            )
                                            .clicked()
                                        {
                                            actions.push(Action::ResumeAll);
                                        }
                                    } else if has_open_work && self.can_start_run() {
                                        let btn = transport_button("Run", TEAL, p, dark);
                                        if ui
                                            .add(btn)
                                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                                            .on_hover_text("Start following the workspace")
                                            .clicked()
                                        {
                                            actions.push(Action::Run);
                                        }
                                    }
                                }

                                // Secondary Local LLM / Google Colab route pill (hidden gracefully when tight).
                                if viewport_w >= 1060.0_f32 && ui.available_width() >= 96.0_f32 {
                                    if let Some(route) = model
                                        .workspace_route_label
                                        .as_deref()
                                        .filter(|r| {
                                            matches!(
                                                *r,
                                                "Local LLM" | "Google Colab CLI" | "Google Colab"
                                            )
                                        })
                                    {
                                        if paint_route_pill(ui, route, model, p, dark) {
                                            actions.push(Action::Settings);
                                        }
                                    }
                                }

                                // LLM API Tracker pill: full >= 1260px, compact 940..1260px,
                                // cleanly tucked inside Ensemble Pulse tooltip below 940px.
                                let has_quota_alert =
                                    tracker_summary.active_quota_alert.is_some();
                                let tracker_min_w =
                                    if has_quota_alert { 96.0_f32 } else { 114.0_f32 };
                                if (!tuck_tracker_in_pulse || has_quota_alert)
                                    && ui.available_width() >= tracker_min_w
                                {
                                    let api_compact = viewport_w < 1260.0_f32
                                        || ui.available_width() < 215.0_f32;
                                    if crate::desktop::llm_tracker::ui::paint_topbar_pill(
                                        ui,
                                        tracker_summary,
                                        false,
                                        api_compact,
                                        p,
                                        dark,
                                    ) {
                                        actions.push(Action::OpenTool(Tool::Usage));
                                    }
                                }

                                let hydration = &model.hydration;
                                if !hydration.events_complete
                                    && hydration.total_events > hydration.loaded_events
                                    && ui.available_width() >= 86.0_f32
                                {
                                    let label = format!(
                                        "Syncing {}/{}",
                                        compact_event_count(hydration.loaded_events),
                                        compact_event_count(hydration.total_events),
                                    );
                                    let tip = format!(
                                        "Backfilling older timeline history ({} of {} events loaded)",
                                        number(hydration.loaded_events as u64),
                                        number(hydration.total_events as u64),
                                    );
                                    egui::Frame::new()
                                        .fill(p.field)
                                        .stroke(Stroke::new(0.75_f32, p.hairline))
                                        .corner_radius(9)
                                        .inner_margin(egui::Margin::symmetric(7, 2))
                                        .show(ui, |ui| {
                                            ui.add(
                                                egui::Label::new(
                                                    RichText::new(label)
                                                        .monospace()
                                                        .size(10.0_f32)
                                                        .color(p.muted),
                                                )
                                                .wrap_mode(egui::TextWrapMode::Extend)
                                                .selectable(false),
                                            );
                                        })
                                        .response
                                        .on_hover_text(tip);
                                }
                            }
                        },
                    );
                });
            });
        let r = bar.response.rect;
        ctx.layer_painter(bar.response.layer_id).line_segment(
            [
                egui::pos2(r.left(), r.bottom() - 0.5_f32),
                egui::pos2(r.right(), r.bottom() - 0.5_f32),
            ],
            Stroke::new(1.0_f32, p.border),
        );

        // Single merged conditional alert strip (zero stacked top bars: Error > Quota > Notice).
        enum TopAlert {
            Error(String),
            Quota {
                provider: String,
                msg: String,
                free_note: String,
            },
            Notice(String),
        }
        let active_quota = self
            .llm_tracker
            .workspace_summary
            .active_quota_alert
            .clone()
            .filter(|msg| self.quota_banner_dismissed.as_deref() != Some(msg.as_str()));
        let alert = if let Some(err) = self.error.clone().filter(|_| ready) {
            Some(TopAlert::Error(err))
        } else if let Some(quota_msg) = active_quota {
            let provider = self
                .llm_tracker
                .workspace_summary
                .active_quota_provider
                .clone()
                .unwrap_or_else(|| "Model provider".to_owned());
            let free_note = self
                .llm_tracker
                .workspace_summary
                .free_reqs_today
                .map(|(used, cap, hit)| {
                    if hit && used < cap {
                        format!(" ({cap}/{cap} daily cap hit · {used} logged here)")
                    } else if hit {
                        format!(" ({cap}/{cap} daily cap hit · UTC)")
                    } else {
                        format!(" ({used}/{cap} free reqs today UTC)")
                    }
                })
                .unwrap_or_default();
            Some(TopAlert::Quota {
                provider,
                msg: quota_msg,
                free_note,
            })
        } else if !self.notice.is_empty() {
            Some(TopAlert::Notice(self.notice.clone()))
        } else {
            None
        };

        if let Some(alert) = alert {
            let (tone, mix_dark, mix_light, tag, dismiss_tip) = match &alert {
                TopAlert::Error(_) => (CORAL, 0.085_f32, 0.055_f32, "ERROR", "Dismiss"),
                TopAlert::Quota { .. } => {
                    (CORAL, 0.13_f32, 0.085_f32, "QUOTA LIMIT", "Dismiss quota banner")
                }
                TopAlert::Notice(_) => (TEAL, 0.085_f32, 0.055_f32, "NOTICE", "Dismiss"),
            };
            let strip_bg = p
                .panel
                .lerp_to_gamma(tone, if dark { mix_dark } else { mix_light });
            let tone_ink = p.ink_on(tone, strip_bg);
            let mut dismiss = false;
            let alert_bar = egui::TopBottomPanel::top("stage-alert")
                .show_separator_line(false)
                .frame(
                    egui::Frame::new()
                        .fill(strip_bg)
                        .inner_margin(egui::Margin {
                            left: 16,
                            right: 12,
                            top: 5,
                            bottom: 5,
                        }),
                )
                .show(ctx, |ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 6.0_f32;
                        let close = egui::Button::new(
                            RichText::new("×").size(13.0_f32).strong().color(p.muted),
                        )
                        .fill(Color32::TRANSPARENT)
                        .stroke(Stroke::new(0.75_f32, p.border))
                        .corner_radius(5)
                        .min_size(egui::vec2(20.0_f32, 20.0_f32));
                        if ui
                            .add(close)
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .on_hover_text(dismiss_tip)
                            .clicked()
                        {
                            dismiss = true;
                        }
                        if matches!(alert, TopAlert::Quota { .. }) {
                            if viewport_w >= 720.0_f32 {
                                if ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new("Switch provider")
                                                .size(11.0_f32)
                                                .strong()
                                                .color(p.text),
                                        )
                                        .fill(p.panel)
                                        .stroke(Stroke::new(0.85_f32, p.border))
                                        .corner_radius(6)
                                        .min_size(egui::vec2(0.0_f32, 22.0_f32)),
                                    )
                                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                                    .clicked()
                                {
                                    actions.push(Action::Settings);
                                }
                            }
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new(if viewport_w < 840.0_f32 {
                                            "API Tracker"
                                        } else {
                                            "Open API Tracker"
                                        })
                                        .size(11.0_f32)
                                        .strong()
                                        .color(tone_ink),
                                    )
                                    .fill(strip_bg.lerp_to_gamma(CORAL, 0.18_f32))
                                    .stroke(Stroke::new(0.85_f32, p.border_for(CORAL)))
                                    .corner_radius(6)
                                    .min_size(egui::vec2(0.0_f32, 22.0_f32)),
                                )
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .clicked()
                            {
                                actions.push(Action::OpenTool(Tool::Usage));
                            }
                        }
                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = 7.0_f32;
                            ui.label(
                                RichText::new(tag)
                                    .monospace()
                                    .size(9.5_f32)
                                    .strong()
                                    .extra_letter_spacing(0.8_f32)
                                    .color(tone_ink),
                            );
                            match &alert {
                                TopAlert::Error(message) => {
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(message)
                                                .size(12.0_f32)
                                                .color(tone_ink),
                                        )
                                        .wrap()
                                        .selectable(true),
                                    );
                                }
                                TopAlert::Notice(message) => {
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(message)
                                                .size(12.0_f32)
                                                .color(p.text),
                                        )
                                        .wrap()
                                        .selectable(false),
                                    );
                                }
                                TopAlert::Quota {
                                    provider,
                                    msg,
                                    free_note,
                                } => {
                                    let short: String = msg.chars().take(130).collect();
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(format!(
                                                "{provider}{free_note}: {short}"
                                            ))
                                            .size(11.5_f32)
                                            .color(p.text),
                                        )
                                        .truncate(),
                                    )
                                    .on_hover_text(msg);
                                }
                            }
                        });
                    });
                });
            let nr = alert_bar.response.rect;
            let np = ctx.layer_painter(alert_bar.response.layer_id);
            np.rect_filled(
                egui::Rect::from_min_max(
                    egui::pos2(nr.left(), nr.top()),
                    egui::pos2(nr.left() + 3.0_f32, nr.bottom()),
                ),
                0.0_f32,
                tone_ink,
            );
            np.line_segment(
                [
                    egui::pos2(nr.left(), nr.bottom() - 0.5_f32),
                    egui::pos2(nr.right(), nr.bottom() - 0.5_f32),
                ],
                Stroke::new(1.0_f32, p.border.lerp_to_gamma(tone_ink, 0.30_f32)),
            );
            if dismiss {
                match alert {
                    TopAlert::Error(_) => self.error = None,
                    TopAlert::Quota { msg, .. } => self.quota_banner_dismissed = Some(msg),
                    TopAlert::Notice(_) => self.notice.clear(),
                }
            }
        }
    }

    /// Align per-tool selections (`work`, `persona`, `layout.delivery`, inbox)
    /// to the current Stage `Focus` without opening any floating sheet.
    fn sync_selection_from_focus(&mut self) {
        let model = self.stage.model.clone();
        let focus_work = self
            .focus
            .work(&model)
            .filter(|w| !w.is_empty() && *w != self.work)
            .map(str::to_owned);
        if let Some(work) = focus_work {
            self.select_activity(&work);
        }
        match self.focus.clone() {
            Focus::Persona(id) => self.persona = id,
            Focus::Outcome(r) => {
                let owner = model
                    .outcome(&r)
                    .map(|o| o.owner.as_str())
                    .filter(|owner| !owner.is_empty() && model.persona(owner).is_some())
                    .or_else(|| {
                        self.records("outcomes")
                            .iter()
                            .find(|o| inbox::handle(o) == r)
                            .map(|o| s(&o["body"], "owner"))
                            .filter(|owner| !owner.is_empty() && model.persona(owner).is_some())
                    })
                    .map(str::to_owned);
                if let Some(owner) = owner {
                    self.persona = owner;
                }
            }
            Focus::Delivery(r) => {
                if let Some(owner) = model
                    .delivery(&r)
                    .map(|d| d.owner.as_str())
                    .filter(|owner| !owner.is_empty() && model.persona(owner).is_some())
                {
                    self.persona = owner.to_owned();
                }
                self.layout.delivery = r;
            }
            Focus::Event(seq) => {
                if let Some(e) = model.entry(seq).filter(|e| model.persona(&e.actor).is_some()) {
                    self.persona = e.actor.clone();
                }
            }
            Focus::Request(r) => {
                if let Some(id) = request_id(&r) {
                    self.align_human_request(id);
                }
            }
            Focus::None | Focus::Work(_) => {}
        }
    }

    fn align_human_request(&mut self, id: &str) {
        let prev_work = self.work.clone();
        let prev_persona = self.persona.clone();
        self.select_human_request(id);
        if self.work.is_empty() {
            self.work = prev_work;
        }
        if self.persona.is_empty() {
            self.persona = prev_persona;
        }
    }

    /// Change focus and align the per-tool selection (`work`, `persona`,
    /// delivery, inbox) so any deep tool opens on the same thing.
    pub(super) fn set_focus(&mut self, focus: Focus) {
        let out_of_scope = self.stage.scope_work.as_deref().is_some_and(|sw| {
            focus
                .work(&self.stage.model)
                .is_some_and(|fw| !fw.is_empty() && fw != sw)
        });
        if out_of_scope {
            self.stage.scope_work = None;
        }
        self.focus = focus;
        self.sync_selection_from_focus();
    }

    fn prioritize_for_tool(&self, tool: Tool) {
        let h = &self.snapshot.hydration;
        if h.is_complete() {
            return;
        }
        let prio = match tool {
            Tool::Artifacts if !h.assets_complete => Some(data::BackfillPriority::Assets),
            Tool::Delivery | Tool::Inbox | Tool::Usage if !h.status_complete => {
                Some(data::BackfillPriority::FullStatus)
            }
            Tool::Character | Tool::Atlas | Tool::Profile | Tool::Activity
                if !h.decisions_complete =>
            {
                Some(data::BackfillPriority::Decisions)
            }
            _ => None,
        };
        if let Some(prio) = prio {
            self.prioritize_backfill(prio);
        }
    }

    /// Open a deep tool for the current focus.
    pub(super) fn open_tool(&mut self, tool: Tool) {
        self.prioritize_for_tool(tool);
        self.sync_selection_from_focus();
        match tool {
            Tool::Activity if !self.work.is_empty() => {
                let work = self.work.clone();
                self.live_board.show_activity(&work);
                if let Focus::Event(seq) = self.focus {
                    self.live_board.show_event(&work, seq, self.cursor);
                }
            }
            Tool::Profile => {
                if self.persona.is_empty()
                    || self.stage.model.persona(&self.persona).is_none()
                {
                    if let Some(first) = self.stage.model.personas.first() {
                        self.persona = first.id.clone();
                    }
                }
                if !self.persona.is_empty() {
                    self.profile_view = people::ProfileView::Overview;
                    self.align_profile_activity();
                }
            }
            Tool::Character => {
                if self.persona.is_empty()
                    || self.stage.model.persona(&self.persona).is_none()
                {
                    if let Some(first) = self.stage.model.personas.first() {
                        self.persona = first.id.clone();
                    }
                }
            }
            Tool::Inbox => {
                let id = match &self.focus {
                    Focus::Request(r) => request_id(r).map(str::to_owned),
                    _ => None,
                };
                if let Some(id) = id {
                    self.show_human_request(&id);
                } else {
                    self.inbox.list();
                }
            }
            Tool::Agreements if !self.work.is_empty() => {
                self.show_agreements(None);
            }
            Tool::Artifacts => {
                self.stage.artifacts_sidebar_open = true;
                self.stage.artifacts_sidebar_init = true;
            }
            _ => {}
        }
        self.tool = Some(tool);
    }

    /// Switch between sibling tools inside an open sheet without snapping
    /// the sheet's active work/persona back to Stage focus.
    fn switch_sheet_tool(&mut self, tool: Tool) {
        self.prioritize_for_tool(tool);
        match tool {
            Tool::Activity if !self.work.is_empty() => {
                let work = self.work.clone();
                self.live_board.show_activity(&work);
                self.tool = Some(Tool::Activity);
            }
            Tool::Agreements => {
                self.show_agreements(None);
            }
            Tool::Profile => {
                if !self.persona.is_empty() {
                    self.profile_view = people::ProfileView::Overview;
                    self.align_profile_activity();
                }
                self.tool = Some(Tool::Profile);
            }
            other => self.tool = Some(other),
        }
    }

    fn can_dismiss_tool_sheet(&self, ctx: &egui::Context) -> bool {
        let scrim_layer = egui::LayerId::new(egui::Order::Middle, egui::Id::new(TOOL_SCRIM_ID));
        let sheet_layer = self
            .tool
            .map(|t| egui::LayerId::new(egui::Order::Middle, egui::Id::new(tool_sheet_id(t))));
        !self.stage.palette.open
            && self.dialog.is_none()
            && !self.workspace_find.open
            && !self.command_bench.open
            && self.print_preview.is_none()
            && self.export_dialog.is_none()
            && self.intake.is_none()
            && self.finding_notice.is_none()
            && self.role_receipts.is_none()
            && self.rejection.is_none()
            && !self.requested_activities.is_open()
            && !egui::Popup::is_any_open(ctx)
            && ctx.memory(|m| {
                let areas = m.areas();
                m.top_modal_layer().is_none()
                    && !areas.visible_layer_ids().into_iter().any(|layer| {
                        matches!(layer.order, egui::Order::Middle | egui::Order::Foreground)
                            && layer != scrim_layer
                            && Some(layer) != sheet_layer
                            && sheet_layer.is_none_or(|sl| areas.parent_layer(layer) != Some(sl))
                    })
            })
    }

    fn close_tool_sheet(&mut self, ctx: &egui::Context) {
        self.tool = None;
        self.stage.artifacts_sidebar_init = false;
        self.stage.last_sheet_tool = None;
        self.stage.sheet_restore_rect = None;
        self.stage.sheet_restore_pending = false;
        self.delivery_desk.close_overlay();
        self.delivery_desk.set_return("", None);
        self.file_history = Default::default();
        ctx.request_repaint();
    }

    fn apply_stage_actions(&mut self, ctx: &egui::Context, actions: Actions) {
        for action in actions.0 {
            match action {
                Action::OpenTool(tool) => self.open_tool(tool),
                Action::OpenResource(r) => {
                    self.stage.artifacts_sidebar_init = false;
                    self.open_resource(ctx, r);
                }
                Action::Run => self.start_follow(ctx, None),
                Action::FinishRun => match &self.runner_observation {
                    ai_personas::neural::live::RunnerObservation::Observed { session, .. } => {
                        let session = session.id.clone();
                        self.command(ctx, Command::FinishRun { session });
                    }
                    _ => self.finish_following(),
                },
                Action::Pause => self.command(
                    ctx,
                    Command::Control {
                        scope: "global".into(),
                        state: "paused".into(),
                        reason: "Operator paused scheduling from the Stage".into(),
                    },
                ),
                Action::PausePersona(id) => self.command(
                    ctx,
                    Command::Control {
                        scope: format!("persona:{id}"),
                        state: "paused".into(),
                        reason: "Operator paused persona from Stage".into(),
                    },
                ),
                Action::Enable(scope) => self.command(
                    ctx,
                    Command::Control {
                        reason: format!("Operator enabled scheduling for {scope} from the Stage"),
                        scope,
                        state: "running".into(),
                    },
                ),
                Action::ResumeAll => {
                    if let Some(wid) = self.stage.scope_work.clone() {
                        if self.work != wid {
                            self.select_activity(&wid);
                        }
                    } else {
                        let work_has_resumable = |wid: &str| {
                            self.stage.model.work(wid).is_some_and(|w| {
                                w.is_open()
                                    && w.members.iter().any(|m| {
                                        self.stage.model.persona(m).is_some_and(|p| {
                                            matches!(
                                                p.state,
                                                model::NowState::Waiting
                                                    | model::NowState::Stopped
                                            )
                                        })
                                    })
                            })
                        };
                        if !work_has_resumable(&self.work) {
                            let fallback = self
                                .stage
                                .model
                                .works
                                .iter()
                                .find(|w| work_has_resumable(&w.id))
                                .or_else(|| self.stage.model.works.iter().find(|w| w.is_open()))
                                .map(|w| w.id.clone());
                            if let Some(wid) = fallback {
                                self.select_activity(&wid);
                            }
                        }
                    }
                    self.review_resume_all();
                }
                Action::ResumeWork(work) => {
                    if !work.is_empty() && self.work != work {
                        self.select_activity(&work);
                    }
                    self.review_resume_all();
                }
                Action::ResumePersona => self.dialog = Some(self.resume_dialog()),
                Action::ResumePersonaIn { work, persona } => {
                    if !work.is_empty() && self.work != work {
                        self.select_activity(&work);
                    }
                    if !persona.is_empty() {
                        self.persona = persona;
                    }
                    self.dialog = Some(self.resume_dialog());
                }
                Action::NewBrief => self.dialog = Some(Dialog::activity(false)),
                Action::AmendBrief => self.amend_brief(),
                Action::NewConversation => self.dialog = Some(Dialog::activity(true)),
                Action::NewPersona => self.dialog = Some(Dialog::persona(&self.persona)),
                Action::Message { work, persona } => {
                    self.open_home_message(&work, &persona);
                }
                Action::SendMessage { work, persona, text } => {
                    let text = text.trim().to_owned();
                    if !text.is_empty() {
                        if persona.is_empty() || persona == "*" {
                            let members: Vec<String> = self
                                .stage
                                .model
                                .work(&work)
                                .map(|w| w.members.clone())
                                .unwrap_or_default();
                            if members.is_empty() {
                                self.error =
                                    Some("No personas have joined this work yet.".into());
                            } else if members.len() == 1 {
                                self.command(
                                    ctx,
                                    Command::Message {
                                        work,
                                        persona: members[0].clone(),
                                        text,
                                        files: Default::default(),
                                        reply_to: None,
                                        delivery: None,
                                    },
                                );
                                self.notice = "Sending message…".into();
                            } else {
                                let operator = self.operator.trim().to_owned();
                                self.busy = true;
                                self.error = None;
                                self.notice = "Sending message…".into();
                                let (root, tx, ctx) =
                                    (self.root.clone(), self.tx.clone(), ctx.clone());
                                std::thread::spawn(move || {
                                    let result =
                                        members.into_iter().try_fold(Value::Null, |_, member| {
                                            operator_call(
                                                &root,
                                                &operator,
                                                Command::Message {
                                                    work: work.clone(),
                                                    persona: member,
                                                    text: text.clone(),
                                                    files: Default::default(),
                                                    reply_to: None,
                                                    delivery: None,
                                                },
                                                None,
                                            )
                                        });
                                    let _ = tx.send(Update::Done {
                                        result,
                                        start_workspace: false,
                                    });
                                    ctx.request_repaint();
                                });
                            }
                        } else {
                            self.command(
                                ctx,
                                Command::Message {
                                    work,
                                    persona,
                                    text,
                                    files: Default::default(),
                                    reply_to: None,
                                    delivery: None,
                                },
                            );
                            self.notice = "Sending message…".into();
                        }
                    }
                }
                Action::ReviewDelivery { delivery, brief, reject, reason } => {
                    let head = self
                        .stage
                        .model
                        .delivery(&delivery)
                        .and_then(|d| self.stage.model.work(&d.work))
                        .map(|w| w.brief.clone())
                        .filter(|b| !b.is_empty());
                    let brief = if !brief.is_empty() {
                        brief
                    } else {
                        head.clone().unwrap_or_default()
                    };
                    if brief.is_empty() {
                        self.error = Some("Brief reference unavailable for this delivery.".into());
                        continue;
                    }
                    let current_brief = head.filter(|h| h != &brief);
                    let reason = if reason.trim().is_empty() {
                        if reject {
                            "Returned for changes from Stage".to_owned()
                        } else {
                            "Accepted from Stage".to_owned()
                        }
                    } else {
                        reason.trim().to_owned()
                    };
                    self.command(
                        ctx,
                        Command::Accept {
                            delivery,
                            brief,
                            current_brief,
                            reject,
                            reason,
                        },
                    );
                    self.notice = "Recording review…".into();
                }
                Action::RespondRequest { request, note } => {
                    let note = note.trim().to_owned();
                    if !note.is_empty() {
                        let operator = self.operator.trim();
                        let claimed_by_other = self
                            .records("human_requests")
                            .iter()
                            .find(|r| inbox::handle(r) == request)
                            .is_some_and(|r| {
                                r["body"]["state"] == "in_progress"
                                    && r["body"]["claimed_by"]
                                        .as_str()
                                        .is_some_and(|h| !h.is_empty() && h != operator)
                            });
                        let response = if claimed_by_other {
                            ai_personas::neural::human_requests::Response::Contribute
                        } else {
                            ai_personas::neural::human_requests::Response::Complete
                        };
                        self.command(
                            ctx,
                            Command::HumanRespond {
                                request,
                                response,
                                note,
                                files: Default::default(),
                                field_report: Default::default(),
                            },
                        );
                        self.notice = "Sending reply…".into();
                    }
                }
                Action::SetScope(scope) => {
                    if let Some(ref wid) = scope {
                        self.select_activity(wid);
                    }
                    self.stage.scope_work = scope;
                }
                Action::FilterDeliveriesReview => {
                    self.stage.canvas.delivery_filter = canvas::DeliveryFilter::Unreviewed;
                }
                Action::Find => {
                    if !self.snapshot.hydration.events_complete {
                        self.prioritize_backfill(data::BackfillPriority::Events);
                    }
                    self.open_workspace_find(ctx);
                }
                Action::Settings => self.open_workspace_settings(),
                Action::Library => self.open_library(),
                Action::FileViewer => file_desk::request(ctx, false),
                Action::CommandBench => {
                    self.command_bench.open = true;
                    ctx.request_repaint();
                }
                Action::OpenRelationships => {
                    self.open_tool(Tool::Profile);
                    self.profile_view = people::ProfileView::Connections;
                }
                Action::OperatorDesk => self.operator_desk.open(),
                Action::ToggleTheme => {
                    self.layout.dark = !self.layout.dark;
                    theme::apply(ctx, self.layout.dark, self.layout.scale);
                    self.save_layout();
                    ctx.request_repaint();
                }
                Action::ToggleDrawer => {
                    self.stage.drawer_collapsed = !self.stage.drawer_collapsed;
                    ctx.request_repaint();
                }
                Action::Palette => {
                    self.stage.palette.toggle();
                    if self.stage.palette.open {
                        self.workspace_find.close();
                    }
                    ctx.request_repaint();
                }
                Action::ToggleMindStream => {
                    if self.stage.stream.size == stream::DockSize::Ticker {
                        self.stage.stream.set_size(stream::DockSize::Docked);
                        self.stage.stream.mode = stream::DockMode::LiveAndChanges;
                    } else if self.stage.stream.mode != stream::DockMode::LiveAndChanges {
                        self.stage.stream.mode = stream::DockMode::LiveAndChanges;
                        if self.stage.stream.size == stream::DockSize::Expanded {
                            self.stage.stream.set_size(stream::DockSize::Docked);
                        }
                    } else {
                        self.stage.stream.set_size(stream::DockSize::Ticker);
                    }
                    ctx.request_repaint();
                }
                Action::OpenMindStream => {
                    if self.stage.stream.size == stream::DockSize::Ticker {
                        self.stage.stream.set_size(stream::DockSize::Docked);
                    }
                    self.stage.stream.mode = stream::DockMode::LiveAndChanges;
                    ctx.request_repaint();
                }
                Action::OpenDockMode(mode) => {
                    if self.tool.is_some() {
                        self.close_tool_sheet(ctx);
                    }
                    self.stage.stream.mode = mode;
                    self.stage.stream.set_size(stream::DockSize::Docked);
                    ctx.request_repaint();
                }
                Action::ToggleDeltaStage => {
                    if self.tool.is_some() {
                        self.close_tool_sheet(ctx);
                    }
                    if self.stage.delta_view.expanded {
                        self.stage.delta_view.collapse();
                    } else {
                        if self.stage.delta_view.selected_rev_id.is_none() {
                            if let Some(latest) = self.delta_ledger.revisions.last() {
                                self.stage.delta_view.selected_rev_id = Some(latest.id);
                            }
                        }
                        self.stage.delta_view.expanded = true;
                    }
                    self.stage.sync_dock_for_delta_expand(ctx, None);
                    ctx.request_repaint();
                }
                Action::InspectFlowRelay { relay_id, expand } => {
                    if self.tool.is_some() {
                        self.close_tool_sheet(ctx);
                    }
                    self.stage.delta_view.collapse();
                    self.stage.stream.select_flow_relay(relay_id, expand);
                    ctx.request_repaint();
                }
                Action::ToggleFlowStage => {
                    if self.tool.is_some() {
                        self.close_tool_sheet(ctx);
                    }
                    self.stage.delta_view.collapse();
                    if self.stage.stream.mode == stream::DockMode::FlowAndOutputs
                        && self.stage.stream.size == stream::DockSize::Expanded
                    {
                        self.stage.stream.set_size(stream::DockSize::Docked);
                    } else {
                        self.stage.stream.mode = stream::DockMode::FlowAndOutputs;
                        self.stage.stream.set_size(stream::DockSize::Expanded);
                    }
                    ctx.request_repaint();
                }
                Action::OpenCommandReceipt(receipt) => {
                    let cmd = self.command_bench.locate(receipt);
                    self.command(ctx, cmd);
                    ctx.request_repaint();
                }
                Action::OpenRejection(seq) => {
                    self.open_rejection(ctx, seq);
                }
                Action::RequestFlowDetail(key) => {
                    let _ = self.flow_details.get_or_request(key, &self.flow_worker);
                }
                Action::LoadOlderFlow => {
                    self.flow_worker.load_older(80);
                }
            }
        }
        self.stage.sync_dock_for_delta_expand(ctx, None);
    }

    pub(super) fn open_library(&mut self) {
        if self.running {
            if let Err(error) = operator_desk::open_window(None, &self.operator) {
                self.error = Some(error.to_string());
            }
        } else if !self.busy {
            self.show_library = true;
        }
    }

    /// The floating frameless Studio deep-tool sheet. The Stage stays underneath.
    fn tool_sheet(&mut self, ctx: &egui::Context) {
        let Some(tool) = self.tool else { return };
        let sheet_id_str = tool_sheet_id(tool);
        if self.stage.last_sheet_tool != Some(tool) {
            if self
                .stage
                .last_sheet_tool
                .is_some_and(|prev| tool_sheet_id(prev) != sheet_id_str)
            {
                self.stage.sheet_restore_rect = None;
                self.stage.sheet_restore_pending = false;
            }
            if tool == Tool::Artifacts {
                self.stage.artifacts_sidebar_init = false;
            }
            self.stage.last_sheet_tool = Some(tool);
        }

        let mut open = true;
        let dark = self.layout.dark;
        let p = theme::Palette::new(dark);
        let screen = ctx.content_rect();
        let bounds = screen.shrink(8.0_f32);
        let maximized = self.stage.sheet_maximized;
        let dismissable = self.can_dismiss_tool_sheet(ctx);
        let scrim_id = egui::Id::new(TOOL_SCRIM_ID);
        let sheet_id = egui::Id::new(sheet_id_str);
        let scrim_layer = egui::LayerId::new(egui::Order::Middle, scrim_id);
        let sheet_layer = egui::LayerId::new(egui::Order::Middle, sheet_id);
        let scrim_color = Color32::from_black_alpha(if dark { 115 } else { 72 });
        let scrim_clicked = egui::Area::new(scrim_id)
            .order(egui::Order::Middle)
            .fixed_pos(screen.min)
            .default_size(screen.size())
            .movable(false)
            .constrain(false)
            .fade_in(false)
            .show(ctx, |ui| {
                let (_rect, resp) =
                    ui.allocate_exact_size(screen.size(), egui::Sense::click_and_drag());
                ui.painter().rect_filled(screen, 0.0_f32, scrim_color);
                resp.clicked()
            })
            .inner;
        ctx.set_sublayer(scrim_layer, sheet_layer);

        let corner_r: u8 = if maximized { 6 } else { 10 };
        let sheet_frame = egui::Frame::new()
            .fill(p.canvas)
            .stroke(Stroke::new(1.0_f32, p.border))
            .corner_radius(egui::CornerRadius::same(corner_r))
            .shadow(egui::Shadow {
                offset: [0, 10],
                blur: 28,
                spread: 0,
                color: Color32::from_black_alpha(if dark { 145 } else { 52 }),
            })
            .inner_margin(egui::Margin::ZERO);
        let frame_chrome = sheet_frame.total_margin().sum() + egui::vec2(2.0_f32, 2.0_f32);
        let max_size = (bounds.size() - frame_chrome).max(egui::vec2(1.0_f32, 1.0_f32));
        let is_canvas_tool = matches!(tool, Tool::Artifacts | Tool::Delivery);
        // Slim 34px header & edge-to-edge canvas for Artifacts/Delivery; 40px + editorial margins otherwise.
        let header_h = if is_canvas_tool { 34.0_f32 } else { 40.0_f32 };
        let header_margin = if is_canvas_tool {
            egui::Margin::symmetric(12, 4)
        } else {
            egui::Margin::symmetric(12, 6)
        };
        let header_btn_sz = if is_canvas_tool { 22.0_f32 } else { 26.0_f32 };
        let body_margin = if is_canvas_tool {
            egui::Margin::ZERO
        } else {
            egui::Margin::symmetric(14, 10)
        };
        let header_and_body_chrome_h =
            header_h + f32::from(body_margin.top) + f32::from(body_margin.bottom);
        let min_size = egui::vec2(
            640.0_f32.min(max_size.x),
            (400.0_f32 + header_and_body_chrome_h).min(max_size.y),
        );
        let default_size = if is_canvas_tool {
            egui::vec2(
                (bounds.width() * 0.92_f32).clamp(min_size.x, max_size.x),
                (bounds.height() * 0.92_f32).clamp(min_size.y, max_size.y),
            )
        } else if tool == Tool::Usage {
            egui::vec2(
                (bounds.width() * 0.88_f32)
                    .min(1280.0_f32)
                    .clamp(min_size.x, max_size.x),
                (bounds.height() * 0.88_f32).clamp(min_size.y, max_size.y),
            )
        } else {
            egui::vec2(
                (bounds.width() * 0.74_f32).min(1200.0_f32).clamp(min_size.x, max_size.x),
                (bounds.height() * 0.82_f32).clamp(min_size.y, max_size.y),
            )
        };
        let default_pos = bounds.center() - default_size * 0.5_f32;

        let (sheet_title, sheet_subtitle, sheet_accent) = self.tool_sheet_identity(tool, p);
        let a11y_title = match &sheet_subtitle {
            Some(sub) => format!("{sheet_title} · {sub}"),
            None => sheet_title.to_owned(),
        };

        let restoring = !maximized && self.stage.sheet_restore_pending;
        let mut win = egui::Window::new(a11y_title)
            .id(sheet_id)
            .order(egui::Order::Middle)
            .title_bar(false)
            .collapsible(false)
            .constrain_to(bounds)
            .frame(sheet_frame);
        win = if maximized {
            win.resizable(false)
                .movable(false)
                .fixed_pos(bounds.min)
                .fixed_size(max_size)
        } else if restoring {
            let restore_rect = self.stage.sheet_restore_rect;
            let target_size = restore_rect
                .map(|r| (r.size() - frame_chrome).clamp(min_size, max_size))
                .unwrap_or(default_size);
            let target_pos = restore_rect
                .map(|r| {
                    egui::pos2(
                        r.min.x.clamp(bounds.left(), (bounds.right() - target_size.x).max(bounds.left())),
                        r.min.y.clamp(bounds.top(), (bounds.bottom() - target_size.y).max(bounds.top())),
                    )
                })
                .unwrap_or(default_pos);
            win.movable(true)
                .current_pos(target_pos)
                .fixed_size(target_size)
        } else {
            win.resizable(true)
                .movable(true)
                .min_size(min_size)
                .max_size(max_size)
                .default_size(default_size)
                .default_pos(default_pos)
        };

        let mut toggle_maximize = false;
        let win_resp = win.show(ctx, |ui| {
            let target_min = if maximized { max_size } else { min_size };
            ui.set_min_size(target_min);
            let mut active = tool;

            // Custom Studio sheet header bar pinned strictly to the top of the sheet.
            let mut switch_to: Option<Tool> = None;
            let header_resp =
                egui::TopBottomPanel::top(egui::Id::new(("stage-tool-sheet-header", sheet_id_str)))
                .exact_height(header_h)
                .show_separator_line(false)
                .frame(
                    egui::Frame::new()
                        .fill(p.header)
                        .corner_radius(egui::CornerRadius {
                            nw: corner_r,
                            ne: corner_r,
                            sw: 0,
                            se: 0,
                        })
                        .inner_margin(header_margin),
                )
                .show_inside(ui, |ui| {
                    let sheet_w = ui.available_width();
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 6.0_f32;
                        ui.spacing_mut().button_padding = egui::vec2(7.0_f32, 3.0_f32);
                        let close_btn = egui::Button::new(
                            RichText::new("×")
                                .size(if is_canvas_tool { 14.0_f32 } else { 15.0_f32 })
                                .strong()
                                .color(p.text),
                        )
                        .fill(p.field)
                        .stroke(Stroke::new(0.85_f32, p.border))
                        .corner_radius(6)
                        .min_size(egui::vec2(header_btn_sz, header_btn_sz));
                        if ui
                            .add(close_btn)
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .on_hover_text("Close sheet (Esc)")
                            .clicked()
                        {
                            open = false;
                        }
                        if sheet_maximize_button(ui, maximized, header_btn_sz, p) {
                            toggle_maximize = true;
                        }
                        let esc_label = if sheet_w >= 680.0_f32 {
                            "Esc · return to Stage"
                        } else {
                            "Esc"
                        };
                        let esc_pill = egui::Button::new(
                            RichText::new(esc_label)
                                .monospace()
                                .size(10.0_f32)
                                .color(p.muted),
                        )
                        .fill(p.field)
                        .stroke(Stroke::new(0.75_f32, p.hairline))
                        .corner_radius(10)
                        .min_size(egui::vec2(
                            0.0_f32,
                            if is_canvas_tool { 20.0_f32 } else { 22.0_f32 },
                        ))
                        .wrap_mode(egui::TextWrapMode::Extend);
                        if ui
                            .add(esc_pill)
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .on_hover_text("Close sheet and return to the Stage (Esc)")
                            .clicked()
                        {
                            open = false;
                        }

                        // Left side: active return breadcrumb pills (0px when inactive) + family tabs OR title + clipped subtitle.
                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            let prev_x = ui.spacing().item_spacing.x;
                            ui.spacing_mut().item_spacing.x = 0.0_f32;
                            let mut any_return = false;
                            any_return |=
                                paint_return_pill(ui, p, dark, |ui| self.file_history_return(ui));
                            any_return |=
                                paint_return_pill(ui, p, dark, |ui| self.board_return(ui));
                            any_return |=
                                paint_return_pill(ui, p, dark, |ui| self.rejection_return(ui));
                            ui.spacing_mut().item_spacing.x = prev_x;
                            if any_return {
                                top_bar_divider(ui, p);
                            }
                            ui.spacing_mut().item_spacing.x = 7.0_f32;
                            if let Some((items, tone)) = self.tool_sheet_family(active, p) {
                                ui.spacing_mut().button_padding = egui::vec2(9.0_f32, 3.0_f32);
                                for &(target, label) in items {
                                    let is_active = target == active;
                                    let (fill, ink, stroke) = if is_active {
                                        let bg = p.panel.lerp_to_gamma(
                                            tone,
                                            if dark { 0.22_f32 } else { 0.13_f32 },
                                        );
                                        let fg = p.ink_on(tone, bg);
                                        (bg, fg, Stroke::new(1.0_f32, fg.gamma_multiply(0.65_f32)))
                                    } else {
                                        (p.field, p.muted, Stroke::new(0.8_f32, p.border))
                                    };
                                    let mut text = RichText::new(label).size(12.0_f32).color(ink);
                                    if is_active {
                                        text = text.strong();
                                    }
                                    let btn = egui::Button::new(text)
                                        .fill(fill)
                                        .stroke(stroke)
                                        .corner_radius(7)
                                        .min_size(egui::vec2(0.0_f32, 24.0_f32))
                                        .wrap_mode(egui::TextWrapMode::Extend);
                                    if ui
                                        .add(btn)
                                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                                        .clicked()
                                        && !is_active
                                    {
                                        switch_to = Some(target);
                                    }
                                }
                                if let Some(sub) = sheet_subtitle.as_deref() {
                                    if ui.available_width() > 48.0_f32 {
                                        top_bar_divider(ui, p);
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(sub)
                                                    .size(12.5_f32)
                                                    .color(p.muted),
                                            )
                                            .truncate()
                                            .selectable(false),
                                        )
                                        .on_hover_text(sub);
                                    }
                                }
                            } else {
                                let (dot_r, _) = ui.allocate_exact_size(
                                    egui::vec2(7.0_f32, 7.0_f32),
                                    egui::Sense::hover(),
                                );
                                ui.painter().circle_filled(
                                    dot_r.center(),
                                    3.2_f32,
                                    p.ink_on(sheet_accent, p.header),
                                );
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(sheet_title)
                                            .size(13.5_f32)
                                            .strong()
                                            .color(p.text),
                                    )
                                    .wrap_mode(egui::TextWrapMode::Extend)
                                    .selectable(false),
                                );
                                if let Some(sub) = sheet_subtitle.as_deref() {
                                    if ui.available_width() > 42.0_f32 {
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new("·")
                                                    .size(12.5_f32)
                                                    .color(p.muted),
                                            )
                                            .selectable(false),
                                        );
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(sub)
                                                    .size(12.5_f32)
                                                    .color(p.muted),
                                            )
                                            .truncate()
                                            .selectable(false),
                                        )
                                        .on_hover_text(sub);
                                    }
                                }
                            }
                        });
                    });
                });
            let hr = header_resp.response.rect;
            design::specimen_card_chrome(
                ui.painter(),
                hr,
                f32::from(corner_r),
                Some(sheet_accent),
                p,
                dark,
            );
            ui.painter().line_segment(
                [
                    egui::pos2(hr.left(), hr.bottom() - 0.5_f32),
                    egui::pos2(hr.right(), hr.bottom() - 0.5_f32),
                ],
                Stroke::new(1.0_f32, p.border),
            );

            if let Some(next) = switch_to {
                self.switch_sheet_tool(next);
                active = next;
            }

            // Sheet body fills the full remaining height directly below the header bar.
            let body_rect = ui.available_rect_before_wrap();
            egui::CentralPanel::default()
                .frame(
                    egui::Frame::new()
                        .fill(Color32::TRANSPARENT)
                        .inner_margin(body_margin),
                )
                .show_inside(ui, |ui| match active {
                    Tool::Activity => self.studio(ui),
                    Tool::Delivery => self.home_package_page(ui),
                    Tool::Profile => self.people(ui),
                    Tool::Inbox => self.human_inbox(ui),
                    Tool::Responsibilities => self.responsibility_board(ui),
                    Tool::Agreements => self.agreements(ui),
                    Tool::Artifacts => self.artifacts(ui),
                    Tool::Character => self.character(ui),
                    Tool::Atlas => self.character_atlas(ui),
                    Tool::Usage => {
                        let (tracker_actions, show_audit) =
                            crate::desktop::llm_tracker::ui::show_console(
                                ui,
                                &mut self.llm_tracker,
                                true,
                                true,
                            );
                        if show_audit {
                            self.usage_panel(ui);
                        }
                        for act in tracker_actions {
                            match act {
                                crate::desktop::llm_tracker::TrackerAction::OpenConnectionSettings => {
                                    self.open_workspace_settings();
                                }
                                crate::desktop::llm_tracker::TrackerAction::OpenWorkspace(dir) => {
                                    self.switch_workspace = Some(dir);
                                }
                            }
                        }
                    }
                });
            ui.expand_to_include_rect(body_rect);
        });

        if restoring {
            self.stage.sheet_restore_pending = false;
            ctx.request_repaint();
        } else if !maximized {
            if let Some(resp) = win_resp {
                self.stage.sheet_restore_rect = Some(resp.response.rect);
            }
        }
        if toggle_maximize {
            self.stage.sheet_maximized = !self.stage.sheet_maximized;
            if !self.stage.sheet_maximized {
                self.stage.sheet_restore_pending = true;
            }
            ctx.request_repaint();
        }
        if scrim_clicked && dismissable {
            open = false;
        }
        if !open {
            self.close_tool_sheet(ctx);
        } else if self.tool != Some(Tool::Delivery) {
            self.delivery_desk.close_overlay();
        }
    }

    fn tool_sheet_identity(
        &self,
        tool: Tool,
        p: theme::Palette,
    ) -> (&'static str, Option<String>, Color32) {
        let clipped_work = || {
            (!self.work.is_empty()).then(|| model::clip(self.stage.model.work_title(&self.work), 48))
        };
        match tool {
            Tool::Activity | Tool::Responsibilities | Tool::Agreements => {
                (tool.title(), clipped_work(), p.accent)
            }
            Tool::Delivery => {
                let sub = self
                    .stage
                    .model
                    .delivery(&self.layout.delivery)
                    .map(|d| d.title.trim())
                    .filter(|t| !t.is_empty())
                    .map(|name| model::clip(name, 52));
                (tool.title(), sub, TEAL)
            }
            Tool::Profile | Tool::Character => {
                let hue = if !self.persona.is_empty() {
                    persona_color(&self.persona)
                } else {
                    TEAL
                };
                let sub = (!self.persona.is_empty())
                    .then(|| model::clip(self.label(&self.persona), 36));
                (tool.title(), sub, hue)
            }
            Tool::Atlas => {
                let hue = if !self.persona.is_empty() {
                    persona_color(&self.persona)
                } else {
                    TEAL
                };
                (tool.title(), None, hue)
            }
            Tool::Inbox => {
                let heading = if self.inbox.showing("") {
                    "Needs you"
                } else {
                    "Request"
                };
                (heading, clipped_work(), p.amber)
            }
            Tool::Usage => (tool.title(), clipped_work(), p.accent),
            Tool::Artifacts => {
                let sub = if !self.selected_reference.is_empty() {
                    let active_name = self
                        .viewer
                        .viewed_member()
                        .map(|m| m.name().to_owned())
                        .or_else(|| self.viewer.current_source_name())
                        .or_else(|| {
                            let meta_path = s(&self.preview_metadata, "path");
                            (!meta_path.is_empty()).then(|| {
                                meta_path
                                    .rsplit('/')
                                    .next()
                                    .filter(|n| !n.is_empty())
                                    .unwrap_or(meta_path)
                                    .to_owned()
                            })
                        })
                        .or_else(|| {
                            self.snapshot
                                .assets
                                .iter()
                                .find(|a| a["reference"] == self.selected_reference)
                                .map(|a| s(&a["body"], "path"))
                                .filter(|path| !path.is_empty())
                                .map(|path| {
                                    path.rsplit('/')
                                        .next()
                                        .filter(|n| !n.is_empty())
                                        .unwrap_or(path)
                                        .to_owned()
                                })
                        })
                        .unwrap_or_else(|| self.selected_reference.clone());
                    Some(model::clip(&active_name, 48))
                } else {
                    clipped_work()
                };
                ("Files", sub, TEAL)
            }
        }
    }

    fn tool_sheet_family(
        &self,
        current: Tool,
        p: theme::Palette,
    ) -> Option<(&'static [(Tool, &'static str)], Color32)> {
        match current {
            Tool::Activity | Tool::Responsibilities | Tool::Agreements => Some((
                &[
                    (Tool::Activity, "Activity"),
                    (Tool::Responsibilities, "Responsibilities"),
                    (Tool::Agreements, "Agreements"),
                ],
                p.accent,
            )),
            Tool::Profile | Tool::Character | Tool::Atlas => {
                let hue = if !self.persona.is_empty() {
                    persona_color(&self.persona)
                } else {
                    TEAL
                };
                Some((
                    &[
                        (Tool::Profile, "Profile"),
                        (Tool::Character, "Character Lab"),
                        (Tool::Atlas, "Character Atlas"),
                    ],
                    hue,
                ))
            }
            _ => None,
        }
    }

    fn responsibility_board(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let cursor = self.home_index.latest_event(&self.work).unwrap_or(0);
        match self.responsibilities.show(ui, &self.root, &self.work, cursor, self.operator.trim(), self.busy) {
            Some(responsibilities::Action::SetRole(draft)) => self.save_role_draft(&ctx, draft),
            Some(responsibilities::Action::BriefSource(link)) => self.open_board_brief_source(&ctx, link),
            Some(responsibilities::Action::ChangeActivity { reopen, brief }) => {
                self.dialog = Some(Dialog::ActivityState { work: self.work.clone(), expected: brief, reopen, reason: String::new() })
            }
            Some(responsibilities::Action::Inspect(reference)) => self.open_board_source(&ctx, reference),
            Some(responsibilities::Action::OpenRequest(id)) => self.open_board_request(id),
            Some(responsibilities::Action::SaveOutside { reference, source, title }) => {
                self.export_closure_files(reference, source, &title)
            }
            Some(responsibilities::Action::RoleReceipts(r)) => self.open_role_receipts(&ctx, r),
            Some(responsibilities::Action::Message { person, text }) => {
                self.dialog = Some(Dialog::Participation {
                    work: self.work.clone(),
                    title: self.task_title().into(),
                    action: dialogs::Action::Message,
                    person,
                    text,
                    reply_to: None,
                    sources: Default::default(),
                })
            }
            Some(responsibilities::Action::Invite(person)) => {
                self.dialog = Some(Dialog::Participation {
                    work: self.work.clone(),
                    title: self.task_title().into(),
                    action: dialogs::Action::Invite,
                    person,
                    text: String::new(),
                    reply_to: None,
                    sources: Default::default(),
                })
            }
            None => {}
        }
    }

    fn usage_panel(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let activities: Vec<(String, String)> =
            self.home_index.activities.iter().map(|a| (a.id.clone(), a.title.clone())).collect();
        let generation = self.stage.model.generation;
        let cache_hit = self.stage.usage_sigils_generation == generation
            && self.stage.usage_sigils_work.as_deref() == Some(self.work.as_str());
        if !cache_hit {
            let wf = (!self.work.is_empty()).then_some(self.work.as_str());
            self.stage.usage_sigils = if !self.stage.model.personas.is_empty() {
                self.stage
                    .model
                    .personas
                    .iter()
                    .map(|p| {
                        let spec = if wf.is_none() || p.work.as_deref() == wf {
                            p.sigil
                        } else {
                            self.persona_sigil_spec(&p.id, wf)
                        };
                        (p.id.clone(), spec)
                    })
                    .collect()
            } else {
                self.records("personas")
                    .iter()
                    .filter_map(|p| {
                        let id = s(&p["body"], "id");
                        (!id.is_empty()).then(|| (id.to_owned(), self.persona_sigil_spec(id, wf)))
                    })
                    .collect()
            };
            self.stage.usage_sigils_generation = generation;
            self.stage.usage_sigils_work = Some(self.work.clone());
        }
        let assessments = self.snapshot.assessments.len();
        if let Some(reference) = self.usage.show(
            ui,
            &self.root,
            &mut self.work,
            &activities,
            &self.snapshot.status,
            &self.stage.usage_sigils,
            assessments,
        ) {
            self.open_resource(&ctx, reference);
        }
    }
}

/// Distinct window ID per tool size tier so opening a standard 74%×82% tool
/// (e.g. Responsibilities) never shrinks 92%×92% canvas tools (Files / Delivery)
/// or the 88%×88% Usage console via egui's persisted window size.
fn tool_sheet_id(tool: Tool) -> &'static str {
    match tool {
        Tool::Artifacts | Tool::Delivery => "stage-tool-sheet-canvas",
        Tool::Usage => "stage-tool-sheet-usage",
        _ => TOOL_SHEET_ID,
    }
}

/// Hue for a persona's live state.
pub(crate) fn state_color(state: model::NowState, p: theme::Palette) -> Color32 {
    use model::NowState::*;
    match state {
        Thinking | Acting => TEAL,
        Ready => theme::GREEN,
        Waiting | Invited => p.amber,
        Paused => CORAL,
        Stopped | Idle => p.muted,
    }
}

fn apply_dock_output(
    ctx: &egui::Context,
    dock_out: &stream::DockOutput,
    ledger: &crate::desktop::delta::FileRevisionLedger,
    stream: &mut stream::StreamMonitorState,
    delta_view: &mut canvas::StageDeltaView,
) {
    if let Some(rev_id) = dock_out.open_delta_on_stage {
        if stream.size == stream::DockSize::Expanded {
            stream.set_size(stream::DockSize::Docked);
        }
        let persona_for_rev = ledger
            .revisions
            .iter()
            .find(|r| r.id == rev_id)
            .map(|r| r.persona_id.as_str())
            .filter(|id| !id.is_empty())
            .map(str::to_owned);
        delta_view.open_revision(rev_id, persona_for_rev, true);
        ctx.request_repaint();
    } else if let Some(rev_id) = dock_out.select_revision {
        delta_view.selected_rev_id = Some(rev_id);
        delta_view.follow_live = false;
        ctx.request_repaint();
    }
}

/// Stylized 16px Persona Studio amber compass-star/diamond monogram.
fn paint_studio_monogram(ui: &mut Ui, p: theme::Palette) {
    let (rect, _) = ui.allocate_exact_size(egui::Vec2::splat(16.0_f32), egui::Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }
    let painter = ui.painter();
    let c = rect.center();
    let r = 7.2_f32;
    let w = 2.4_f32;
    let star_fill = p.amber;
    let halo_pts = vec![
        egui::pos2(c.x, c.y - r),
        egui::pos2(c.x + r, c.y),
        egui::pos2(c.x, c.y + r),
        egui::pos2(c.x - r, c.y),
    ];
    painter.add(egui::Shape::closed_line(
        halo_pts,
        Stroke::new(0.8_f32, star_fill.gamma_multiply(0.32_f32)),
    ));
    let vert = vec![
        egui::pos2(c.x, c.y - r),
        egui::pos2(c.x + w, c.y),
        egui::pos2(c.x, c.y + r),
        egui::pos2(c.x - w, c.y),
    ];
    let horiz = vec![
        egui::pos2(c.x + r, c.y),
        egui::pos2(c.x, c.y + w),
        egui::pos2(c.x - r, c.y),
        egui::pos2(c.x, c.y - w),
    ];
    painter.add(egui::Shape::convex_polygon(vert, star_fill, Stroke::NONE));
    painter.add(egui::Shape::convex_polygon(horiz, star_fill, Stroke::NONE));
    painter.circle_filled(c, 1.4_f32, p.panel);
}

fn top_bar_divider(ui: &mut Ui, p: theme::Palette) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(6.0_f32, 18.0_f32), egui::Sense::hover());
    ui.painter().line_segment(
        [egui::pos2(rect.center().x, rect.top()), egui::pos2(rect.center().x, rect.bottom())],
        Stroke::new(1.0_f32, p.hairline),
    );
}

#[derive(Clone, Copy)]
enum PulseMark {
    Solid,
    Half,
    Paused,
    Hollow,
}

#[allow(clippy::too_many_arguments)]
fn paint_ensemble_pulse_ribbon(
    ui: &mut Ui,
    model: &StageModel,
    running: bool,
    stream: &stream::StreamMonitorState,
    delta_count: usize,
    show_metrics: bool,
    tucked_tracker_note: Option<&str>,
    p: theme::Palette,
    dark: bool,
) -> bool {
    let pulse = &model.pulse;
    let live_n = stream::StreamMonitorState::live_count(model).max(pulse.live);
    let bps = stream.total_bytes_per_sec(model);
    let any_streaming = model
        .personas
        .iter()
        .any(|pr| pr.state.is_live() && (pr.live_draft.is_some() || pr.stream_bytes > 0));

    let (mark_kind, status_text, tone, live_pulse) = if pulse.paused > 0 {
        let text = if live_n > 0 {
            format!("{} paused · {} live", pulse.paused, live_n)
        } else {
            format!("{} paused", pulse.paused)
        };
        (PulseMark::Paused, text, CORAL, false)
    } else if live_n > 0 {
        (PulseMark::Solid, format!("{live_n} live"), TEAL, true)
    } else if pulse.finishing && (pulse.runner || running) {
        (PulseMark::Solid, "Finishing…".to_owned(), TEAL, false)
    } else if pulse.ready > 0 && (pulse.runner || running) {
        (PulseMark::Solid, "Starting…".to_owned(), TEAL, false)
    } else if pulse.ready > 0 {
        (PulseMark::Solid, format!("{} ready", pulse.ready), theme::GREEN, false)
    } else if pulse.waiting > 0 || pulse.stopped > 0 {
        let text = match (pulse.waiting, pulse.stopped) {
            (w, s) if w > 0 && s > 0 => format!("{w} wait · {s} stop"),
            (w, _) if w > 0 => format!("{w} waiting"),
            (_, s) => format!("{s} stopped"),
        };
        (PulseMark::Half, text, p.amber, false)
    } else {
        (PulseMark::Hollow, format!("{} idle", model.personas.len()), p.muted, false)
    };

    let metrics_text = if show_metrics && (live_n > 0 || delta_count > 0) {
        if live_n > 0 && bps >= 1.0_f32 {
            if delta_count > 0 {
                Some(format!("{} · {delta_count} Δ", stream::format_rate(bps)))
            } else {
                Some(stream::format_rate(bps))
            }
        } else if live_n > 0 && any_streaming {
            if delta_count > 0 {
                Some(format!("streaming · {delta_count} Δ"))
            } else {
                Some("streaming".to_owned())
            }
        } else if delta_count > 0 {
            Some(format!("{delta_count} Δ"))
        } else {
            None
        }
    } else {
        None
    };

    let status_galley = egui::WidgetText::from(
        RichText::new(&status_text)
            .size(11.5_f32)
            .strong()
            .color(p.text),
    )
    .into_galley(
        ui,
        Some(egui::TextWrapMode::Extend),
        f32::INFINITY,
        egui::TextStyle::Small,
    );
    let metrics_galley = metrics_text.as_deref().map(|txt| {
        egui::WidgetText::from(RichText::new(txt).monospace().size(10.5_f32).color(p.muted))
            .into_galley(
                ui,
                Some(egui::TextWrapMode::Extend),
                f32::INFINITY,
                egui::TextStyle::Small,
            )
    });

    let total_personas = model.personas.len();
    let show_state_bar = total_personas > 0;
    let bar_w = if show_state_bar { 28.0_f32 } else { 0.0_f32 };
    let bar_gap = if show_state_bar { 7.0_f32 } else { 0.0_f32 };
    let metrics_zone = metrics_galley
        .as_ref()
        .map_or(0.0_f32, |g| 7.0_f32 + 1.0_f32 + 7.0_f32 + g.size().x);
    let pad_x = 9.0_f32;
    let dot_zone = 9.0_f32;
    let dot_gap = 5.0_f32;
    let pill_w =
        (pad_x * 2.0_f32 + dot_zone + dot_gap + status_galley.size().x + bar_gap + bar_w + metrics_zone)
            .ceil();
    let pill_h = 26.0_f32;

    let (rect, resp) = ui.allocate_exact_size(egui::vec2(pill_w, pill_h), egui::Sense::click());
    resp.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, true, "Ensemble Pulse")
    });
    let hovered = resp.hovered() || resp.has_focus();
    let open = stream.size != stream::DockSize::Ticker;
    let neutral_idle = tone == p.muted;

    let (fill, ink, border) = if !neutral_idle {
        let mix = if hovered {
            if dark { 0.22_f32 } else { 0.14_f32 }
        } else if open || live_pulse {
            if dark { 0.16_f32 } else { 0.10_f32 }
        } else if dark {
            0.12_f32
        } else {
            0.08_f32
        };
        let bg = p.panel.lerp_to_gamma(tone, mix);
        let fg = p.ink_on(tone, bg);
        let b_col = if hovered || open {
            fg.gamma_multiply(if live_pulse { 0.78_f32 } else { 0.62_f32 })
        } else {
            p.border_for(tone)
        };
        (bg, fg, b_col)
    } else if open {
        let bg = p.panel.lerp_to_gamma(
            p.accent,
            if hovered {
                if dark { 0.17_f32 } else { 0.11_f32 }
            } else if dark {
                0.11_f32
            } else {
                0.07_f32
            },
        );
        let fg = p.ink_on(p.accent, bg);
        (bg, fg, p.border_for(p.accent))
    } else {
        let bg = if hovered { p.hover } else { p.field };
        let fg = if hovered { p.text } else { p.muted };
        (bg, fg, if hovered { p.border.lerp_to_gamma(p.muted, 0.4_f32) } else { p.border })
    };

    let painter = ui.painter().with_clip_rect(rect.expand(1.0_f32));
    let corner = egui::CornerRadius::same(13);
    painter.rect_filled(rect, corner, fill);
    painter.rect_stroke(
        rect,
        corner,
        Stroke::new(if open || hovered { 1.05_f32 } else { 0.85_f32 }, border),
        egui::StrokeKind::Inside,
    );
    if rect.width() > 26.0_f32 {
        painter.line_segment(
            [
                egui::pos2(rect.left() + 12.0_f32, rect.top() + 1.0_f32),
                egui::pos2(rect.right() - 12.0_f32, rect.top() + 1.0_f32),
            ],
            Stroke::new(0.85_f32, p.specular),
        );
    }

    let cy = rect.center().y;
    let mut x = rect.left() + pad_x;

    // Left: animated status dot / vector pulse mark
    let dot_c = egui::pos2(x + dot_zone * 0.5_f32, cy);
    if live_pulse {
        let phase =
            0.45_f32 + 0.55_f32 * (((ui.input(|i| i.time) * 3.2_f64).sin() as f32) * 0.5_f32 + 0.5_f32);
        painter.circle_filled(dot_c, 4.8_f32, ink.gamma_multiply(0.24_f32 * phase));
        painter.circle_filled(dot_c, 2.7_f32, ink);
    } else {
        match mark_kind {
            PulseMark::Solid => {
                painter.circle_filled(dot_c, 3.0_f32, ink);
            }
            PulseMark::Half => {
                painter.circle_stroke(dot_c, 3.0_f32, Stroke::new(1.05_f32, ink));
                painter.circle_filled(dot_c, 1.4_f32, ink);
            }
            PulseMark::Paused => {
                let bw = 1.8_f32;
                let bh = 6.8_f32;
                let gap = 1.5_f32;
                painter.rect_filled(
                    egui::Rect::from_center_size(
                        egui::pos2(dot_c.x - (bw + gap) * 0.5_f32, cy),
                        egui::vec2(bw, bh),
                    ),
                    egui::CornerRadius::same(1),
                    ink,
                );
                painter.rect_filled(
                    egui::Rect::from_center_size(
                        egui::pos2(dot_c.x + (bw + gap) * 0.5_f32, cy),
                        egui::vec2(bw, bh),
                    ),
                    egui::CornerRadius::same(1),
                    ink,
                );
            }
            PulseMark::Hollow => {
                painter.circle_stroke(dot_c, 3.0_f32, Stroke::new(1.05_f32, ink));
            }
        }
    }
    x += dot_zone + dot_gap;

    // Concise status count
    let ssz = status_galley.size();
    painter.galley(egui::pos2(x, cy - ssz.y * 0.5_f32), status_galley, ink);
    x += ssz.x;

    // Center: proportional 28×6px Ensemble State Bar
    if show_state_bar {
        x += bar_gap;
        let track = egui::Rect::from_min_size(egui::pos2(x, cy - 3.0_f32), egui::vec2(bar_w, 6.0_f32));
        painter.rect_filled(track, egui::CornerRadius::same(3), p.plinth);
        painter.rect_stroke(
            track,
            egui::CornerRadius::same(3),
            Stroke::new(0.6_f32, p.hairline),
            egui::StrokeKind::Inside,
        );
        let inner = track.shrink(1.0_f32);
        let total_f = total_personas as f32;
        let active_sum = pulse
            .live
            .saturating_add(pulse.ready)
            .saturating_add(pulse.waiting)
            .saturating_add(pulse.paused);
        let idle_n = total_personas.saturating_sub(active_sum);
        let segments: [(usize, Color32); 5] = [
            (pulse.live, TEAL),
            (pulse.ready, theme::GREEN),
            (pulse.waiting, p.amber),
            (pulse.paused, CORAL),
            (idle_n, p.muted.gamma_multiply(0.55_f32)),
        ];
        let mut sx = inner.left();
        let inner_w = inner.width().max(1.0_f32);
        for (cnt, seg_tone) in segments {
            if cnt == 0 || sx >= inner.right() {
                continue;
            }
            let seg_w = ((cnt as f32 / total_f) * inner_w)
                .max(2.0_f32)
                .min(inner.right() - sx);
            let seg_rect = egui::Rect::from_min_max(
                egui::pos2(sx, inner.top()),
                egui::pos2(sx + seg_w, inner.bottom()),
            );
            let seg_col = if seg_tone == p.muted.gamma_multiply(0.55_f32) {
                p.muted.gamma_multiply(if dark { 0.42_f32 } else { 0.48_f32 })
            } else {
                p.ink_on(seg_tone, p.plinth)
            };
            painter.rect_filled(seg_rect, egui::CornerRadius::same(1), seg_col);
            sx += seg_w;
        }
        x += bar_w;
    }

    // Right: hairline separator + live throughput / delta telemetry (viewport >= 1180px)
    if let Some(mg) = metrics_galley {
        x += 7.0_f32;
        painter.line_segment(
            [egui::pos2(x, cy - 6.0_f32), egui::pos2(x, cy + 6.0_f32)],
            Stroke::new(0.85_f32, ink.gamma_multiply(0.28_f32)),
        );
        x += 8.0_f32;
        let msz = mg.size();
        let m_col = if live_n > 0 { ink } else { p.muted };
        painter.galley(egui::pos2(x, cy - msz.y * 0.5_f32), mg, m_col);
    }

    let mut tip = format!(
        "Ensemble Pulse · Live: {} ({} calls, {} tools) · Ready: {} · Waiting: {} · Paused: {} · Stopped: {}",
        pulse.live, pulse.calls, pulse.tools, pulse.ready, pulse.waiting, pulse.paused, pulse.stopped
    );
    if delta_count > 0 {
        tip.push_str(&format!(
            "\nVisual changes: {delta_count} {}",
            if delta_count == 1 { "revision" } else { "revisions" }
        ));
    }
    if let Some(note) = tucked_tracker_note {
        tip.push('\n');
        tip.push_str(note);
    }
    tip.push_str(if open {
        "\nClick to collapse Living Mind Stream dock"
    } else {
        "\nClick to open Living Mind Stream dock"
    });

    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(tip)
        .clicked()
}

/// Sleek 26×26px Sun/Moon vector theme switcher button.
fn paint_theme_icon_button(ui: &mut Ui, dark: bool, p: theme::Palette) -> bool {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(26.0_f32, 26.0_f32), egui::Sense::click());
    let tip = if dark {
        "Switch to Paper Light"
    } else {
        "Switch to Graphite Dark"
    };
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, tip));
    let hovered = resp.hovered() || resp.has_focus();
    let fill = if hovered { p.hover } else { p.field };
    let stroke = if resp.has_focus() {
        Stroke::new(1.2_f32, p.accent)
    } else if hovered {
        Stroke::new(0.95_f32, p.border.lerp_to_gamma(p.accent, 0.45_f32))
    } else {
        Stroke::new(0.85_f32, p.border)
    };
    let fg = if hovered {
        if dark { p.amber } else { p.text }
    } else {
        p.muted
    };
    let painter = ui.painter();
    painter.rect(
        rect,
        egui::CornerRadius::same(8),
        fill,
        stroke,
        egui::StrokeKind::Inside,
    );
    let c = rect.center();
    if dark {
        // Crisp vector Sun inviting Paper Light
        painter.circle_stroke(c, 3.1_f32, Stroke::new(1.25_f32, fg));
        for i in 0..8 {
            let a = (i as f32) * std::f32::consts::FRAC_PI_4;
            let p0 = c + egui::vec2(a.cos() * 4.9_f32, a.sin() * 4.9_f32);
            let p1 = c + egui::vec2(a.cos() * 6.8_f32, a.sin() * 6.8_f32);
            painter.line_segment([p0, p1], Stroke::new(1.15_f32, fg));
        }
    } else {
        // Crisp vector crescent Moon inviting Graphite Dark
        let moon_c = c + egui::vec2(-0.5_f32, 0.2_f32);
        painter.circle_filled(moon_c, 5.4_f32, fg);
        painter.circle_filled(moon_c + egui::vec2(2.6_f32, -2.0_f32), 4.6_f32, fill);
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(tip)
        .clicked()
}

fn paint_route_pill(
    ui: &mut Ui,
    route: &str,
    model: &StageModel,
    p: theme::Palette,
    dark: bool,
) -> bool {
    let is_colab = matches!(route, "Google Colab CLI" | "Google Colab");
    let display_label = if is_colab { "Google Colab" } else { route };
    let tone = if is_colab { p.blue } else { theme::GREEN };
    let galley = egui::WidgetText::from(
        RichText::new(display_label)
            .size(11.5_f32)
            .strong()
            .color(p.text),
    )
    .into_galley(
        ui,
        Some(egui::TextWrapMode::Extend),
        f32::INFINITY,
        egui::TextStyle::Small,
    );
    let gsz = galley.size();
    let dot_zone = 12.0_f32;
    let pill_w = (dot_zone + gsz.x + 16.0_f32).ceil();
    let pill_h = 24.0_f32;
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(pill_w, pill_h), egui::Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, display_label));
    let hovered = resp.hovered() || resp.has_focus();
    let mix = if hovered {
        if dark { 0.21_f32 } else { 0.14_f32 }
    } else if dark {
        0.14_f32
    } else {
        0.09_f32
    };
    let fill = p.panel.lerp_to_gamma(tone, mix);
    let ink = p.ink_on(tone, fill);
    let border = ink.gamma_multiply(if hovered { 0.65_f32 } else { 0.42_f32 });

    let painter = ui.painter();
    painter.rect(
        rect,
        egui::CornerRadius::same(11),
        fill,
        Stroke::new(if hovered { 1.0_f32 } else { 0.85_f32 }, border),
        egui::StrokeKind::Inside,
    );
    let cy = rect.center().y;
    let dot_c = egui::pos2(rect.left() + 10.0_f32, cy);
    painter.circle_filled(dot_c, 4.2_f32, ink.gamma_multiply(0.22_f32));
    painter.circle_filled(dot_c, 2.4_f32, ink);
    painter.galley(
        egui::pos2(rect.left() + 7.5_f32 + dot_zone, cy - gsz.y * 0.5_f32),
        galley,
        ink,
    );

    let local_model = {
        let mut models: Vec<&str> = model
            .personas
            .iter()
            .filter(|pr| pr.provider_route == route)
            .map(|pr| pr.model.trim())
            .filter(|m| !m.is_empty())
            .collect();
        models.sort_unstable();
        models.dedup();
        match models.as_slice() {
            [only] => Some((*only).to_owned()),
            [first, rest @ ..] => Some(format!("{first} (+{})", rest.len())),
            [] => None,
        }
    };
    let tip = match local_model {
        Some(m) => {
            format!("Connected to {display_label} ({m}) — click to open Connection Settings")
        }
        None => format!("Connected to {display_label} — click to open Connection Settings"),
    };
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(tip)
        .clicked()
}

fn paint_command_pill(
    ui: &mut Ui,
    shortcut: &str,
    viewport_w: f32,
    ready: bool,
    disabled_tip: &str,
    p: theme::Palette,
) -> bool {
    let tier_full = viewport_w >= 1360.0_f32;
    let tier_med = !tier_full && viewport_w >= 1080.0_f32;
    let compact_label = if cfg!(target_os = "macos") {
        "⌘K"
    } else {
        "Ctrl+K"
    };
    let compact_galley = (!tier_full && !tier_med).then(|| {
        egui::WidgetText::from(
            RichText::new(compact_label)
                .monospace()
                .size(11.0_f32)
                .strong(),
        )
        .into_galley(
            ui,
            Some(egui::TextWrapMode::Extend),
            f32::INFINITY,
            egui::TextStyle::Small,
        )
    });
    let pill_w = if tier_full {
        200.0_f32
    } else if tier_med {
        if cfg!(target_os = "macos") {
            132.0_f32
        } else {
            146.0_f32
        }
    } else {
        compact_galley
            .as_ref()
            .map_or(48.0_f32, |g| (g.size().x + 14.0_f32).ceil().max(48.0_f32))
    };
    let pill_h = 26.0_f32;
    let sense = if ready {
        egui::Sense::click()
    } else {
        egui::Sense::hover()
    };
    let (rect, mut resp) = ui.allocate_exact_size(egui::vec2(pill_w, pill_h), sense);
    resp.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, ready, "Jump or command")
    });
    let hovered = ready && (resp.hovered() || resp.has_focus());
    let fill = if hovered { p.hover } else { p.field };
    let stroke = if ready && resp.has_focus() {
        Stroke::new(1.25_f32, p.accent)
    } else if hovered {
        Stroke::new(1.0_f32, p.border.lerp_to_gamma(p.accent, 0.45_f32))
    } else {
        Stroke::new(1.0_f32, p.border)
    };
    let fg = if !ready {
        p.muted.gamma_multiply(0.55_f32)
    } else if hovered {
        p.text
    } else {
        p.muted
    };
    let painter = ui.painter();
    painter.rect(
        rect,
        egui::CornerRadius::same(8),
        fill,
        stroke,
        egui::StrokeKind::Inside,
    );

    if let Some(compact_g) = compact_galley {
        // Ultra-compact platform-correct "⌘K" / "Ctrl+K" keycap pill for narrow widths (< 1080px)
        let sz = compact_g.size();
        painter.galley(
            egui::pos2(rect.center().x - sz.x * 0.5_f32, rect.center().y - sz.y * 0.5_f32),
            compact_g,
            fg,
        );
    } else {
        let icon_rect = egui::Rect::from_center_size(
            egui::pos2(rect.left() + 13.0_f32, rect.center().y),
            egui::Vec2::splat(12.5_f32),
        );
        theme::paint_icon(painter, icon_rect, Icon::Search, fg);

        let key_galley = egui::WidgetText::from(
            RichText::new(shortcut).monospace().size(10.0_f32).color(fg),
        )
        .into_galley(
            ui,
            Some(egui::TextWrapMode::Extend),
            f32::INFINITY,
            egui::TextStyle::Small,
        );
        let key_sz = key_galley.size();
        let key_pad = egui::vec2(5.0_f32, 2.0_f32);
        let key_rect = egui::Rect::from_min_size(
            egui::pos2(
                rect.right() - 5.0_f32 - key_sz.x - key_pad.x * 2.0_f32,
                rect.center().y - (key_sz.y + key_pad.y * 2.0_f32) * 0.5_f32,
            ),
            egui::vec2(key_sz.x + key_pad.x * 2.0_f32, key_sz.y + key_pad.y * 2.0_f32),
        );
        painter.rect(
            key_rect,
            egui::CornerRadius::same(4),
            p.panel,
            Stroke::new(0.7_f32, p.hairline),
            egui::StrokeKind::Inside,
        );
        painter.galley(
            egui::pos2(
                key_rect.center().x - key_sz.x * 0.5_f32,
                key_rect.center().y - key_sz.y * 0.5_f32,
            ),
            key_galley,
            fg,
        );

        let label_x = icon_rect.right() + 6.0_f32;
        let max_label_w = (key_rect.left() - label_x - 5.0_f32).max(16.0_f32);
        let hint = if tier_full { "Jump or command…" } else { "Command…" };
        let label_galley = egui::WidgetText::from(
            RichText::new(hint).size(12.0_f32).color(fg),
        )
        .into_galley(
            ui,
            Some(egui::TextWrapMode::Truncate),
            max_label_w,
            egui::TextStyle::Body,
        );
        let lsz = label_galley.size();
        painter.galley(
            egui::pos2(label_x, rect.center().y - lsz.y * 0.5_f32),
            label_galley,
            fg,
        );
    }

    if ready {
        resp = resp
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(format!(
                "Jump to a persona, work, outcome, delivery, or command ({shortcut})"
            ));
        resp.clicked()
    } else {
        resp.on_hover_text(disabled_tip);
        false
    }
}

fn sheet_maximize_button(ui: &mut Ui, maximized: bool, size: f32, p: theme::Palette) -> bool {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::click());
    let hovered = resp.hovered() || resp.has_focus();
    let fill = if hovered { p.hover } else { p.field };
    let border = if resp.has_focus() {
        Stroke::new(1.1_f32, p.accent)
    } else {
        Stroke::new(0.85_f32, p.border)
    };
    let fg = if hovered { p.text } else { p.muted };
    let painter = ui.painter();
    painter.rect(
        rect,
        egui::CornerRadius::same(6),
        fill,
        border,
        egui::StrokeKind::Inside,
    );
    let c = rect.center();
    if maximized {
        // Restore: overlapping twin window squares.
        let back = egui::Rect::from_center_size(
            egui::pos2(c.x + 1.5_f32, c.y - 1.5_f32),
            egui::vec2(8.0_f32, 7.5_f32),
        );
        let front = egui::Rect::from_center_size(
            egui::pos2(c.x - 1.5_f32, c.y + 1.5_f32),
            egui::vec2(8.0_f32, 7.5_f32),
        );
        painter.rect_stroke(
            back,
            egui::CornerRadius::same(1),
            Stroke::new(1.15_f32, fg.gamma_multiply(0.80_f32)),
            egui::StrokeKind::Inside,
        );
        painter.rect_filled(front, egui::CornerRadius::same(1), fill);
        painter.rect_stroke(
            front,
            egui::CornerRadius::same(1),
            Stroke::new(1.25_f32, fg),
            egui::StrokeKind::Inside,
        );
    } else {
        // Maximize: crisp single studio frame with weighted top bar.
        let box_rect = egui::Rect::from_center_size(c, egui::vec2(10.5_f32, 9.5_f32));
        painter.rect_stroke(
            box_rect,
            egui::CornerRadius::same(1),
            Stroke::new(1.25_f32, fg),
            egui::StrokeKind::Inside,
        );
        painter.line_segment(
            [
                egui::pos2(box_rect.left() + 1.0_f32, box_rect.top() + 2.2_f32),
                egui::pos2(box_rect.right() - 1.0_f32, box_rect.top() + 2.2_f32),
            ],
            Stroke::new(1.3_f32, fg),
        );
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(if maximized {
            "Restore sheet size"
        } else {
            "Maximize sheet"
        })
        .clicked()
}

/// Wraps a legacy `ui.link("← ...")` return hook in a crisp Studio breadcrumb pill
/// while occupying 0px width and 0px height when no return target is active.
pub(super) fn paint_return_pill(
    ui: &mut Ui,
    p: theme::Palette,
    dark: bool,
    render: impl FnOnce(&mut Ui),
) -> bool {
    let bg_slot = ui.painter().add(egui::Shape::Noop);
    let fill = p
        .panel
        .lerp_to_gamma(p.accent, if dark { 0.14_f32 } else { 0.09_f32 });
    let ink = p.ink_on(p.accent, fill);
    let resp = ui
        .scope(|ui| {
            ui.visuals_mut().hyperlink_color = ink;
            ui.style_mut().override_font_id = Some(FontId::proportional(11.5_f32));
            render(ui);
        })
        .response;
    let r = resp.rect;
    if r.width() > 2.0_f32 && r.height() > 2.0_f32 {
        let pill = r.expand2(egui::vec2(6.0_f32, 2.0_f32));
        ui.painter().set(
            bg_slot,
            egui::Shape::Vec(vec![
                egui::epaint::RectShape::filled(pill, egui::CornerRadius::same(10), fill).into(),
                egui::epaint::RectShape::stroke(
                    pill,
                    egui::CornerRadius::same(10),
                    Stroke::new(0.8_f32, ink.gamma_multiply(0.45_f32)),
                    egui::StrokeKind::Inside,
                )
                .into(),
            ]),
        );
        ui.add_space(8.0_f32);
        true
    } else {
        false
    }
}

fn transport_button(label: &str, tone: Color32, p: theme::Palette, dark: bool) -> egui::Button<'_> {
    let neutral = tone == p.muted;
    let fill = if neutral {
        p.field
    } else {
        p.panel.lerp_to_gamma(tone, if dark { 0.16_f32 } else { 0.11_f32 })
    };
    let ink = if neutral { p.muted } else { p.ink_on(tone, fill) };
    let border = if neutral {
        p.border
    } else {
        p.ink(tone).gamma_multiply(0.50_f32)
    };
    egui::Button::new(RichText::new(label).size(12.0_f32).strong().color(ink))
        .fill(fill)
        .stroke(Stroke::new(0.9_f32, border))
        .corner_radius(7)
        .min_size(egui::vec2(0.0_f32, 24.0_f32))
        .wrap_mode(egui::TextWrapMode::Extend)
}

/// Small rounded, clickable pill used by every region for nodes and states.
pub(crate) fn chip(ui: &mut Ui, text: &str, tone: Color32, selected: bool) -> egui::Response {
    let p = theme::palette(ui);
    let dark = ui.visuals().dark_mode;
    let fill = if selected { p.selection } else { p.panel.lerp_to_gamma(tone, if dark { 0.10_f32 } else { 0.07_f32 }) };
    let ink = p.ink_on(tone, fill);
    let button = egui::Button::new(RichText::new(text).size(12.0_f32).color(if selected { p.text } else { ink }))
        .fill(fill)
        .stroke(Stroke::new(if selected { 1.4_f32 } else { 0.8_f32 }, ink.gamma_multiply(if selected { 0.9 } else { 0.45 })))
        .corner_radius(10)
        .wrap_mode(egui::TextWrapMode::Truncate);
    ui.add(button).on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// `12:04` UTC clock for a unix timestamp.
pub(crate) fn clock(ts: i64) -> String {
    format!("{:02}:{:02}", ts.rem_euclid(86400) / 3600, ts.rem_euclid(3600) / 60)
}

fn request_id(reference: &str) -> Option<&str> {
    reference
        .strip_prefix("human_request:")
        .and_then(|rest| rest.rsplit_once('@'))
        .map(|(id, _)| id)
}

fn compact_event_count(n: usize) -> String {
    if n >= 1_000_000 {
        format!("{:.1}M", n as f64 / 1_000_000.0)
    } else if n >= 10_000 {
        format!("{}k", n / 1_000)
    } else if n >= 1_000 {
        let tenths = (n + 50) / 100;
        if tenths % 10 == 0 {
            format!("{}k", tenths / 10)
        } else {
            format!("{:.1}k", tenths as f64 / 10.0)
        }
    } else {
        n.to_string()
    }
}

fn workspace_name(path: &std::path::Path) -> String {
    let leaf = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    if leaf == "state" {
        if let Some(parent) = path.parent().and_then(|p| p.file_name()) {
            return parent.to_string_lossy().into_owned();
        }
    }
    leaf
}
