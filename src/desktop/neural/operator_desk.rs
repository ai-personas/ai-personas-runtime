//! One named operator per workspace window. Open another window rather than
//! relabeling pending messages, field observations, findings or file pickers.
use super::{design, s, theme, Value};
use eframe::egui::{self, RichText, Stroke};
use std::{io, path::Path};

pub(super) fn open_window(root: Option<&Path>, operator: &str) -> io::Result<()> {
    let mut command = std::process::Command::new(std::env::current_exe()?);
    command.arg(format!("--operator={operator}"));
    if let Some(root) = root {
        command.arg("--progress").arg(root);
    }
    // The child opens Studio normally. No run, invitation, restore or draft
    // transfer. Reap it if it closes while the original desk remains open.
    let mut child = command.spawn()?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

// Independent of the task/participation dialog: asking a colleague to open
// their desk must not close the current operator's half-written invitation.
#[derive(Default)]
pub(super) struct Launcher {
    name: Option<String>,
    focus: bool,
    error: Option<String>,
}

impl Launcher {
    pub fn open(&mut self) {
        self.name.get_or_insert_with(String::new);
        self.focus = true;
    }

    pub fn show(&mut self, ctx: &egui::Context, root: &Path, operator: &str) -> Option<String> {
        let name = self.name.as_mut()?;
        let dark = ctx.style().visuals.dark_mode;
        let p = theme::Palette::new(dark);
        let bounds = ctx.content_rect().shrink(12.0_f32);
        let room = bounds.size().max(egui::vec2(240.0_f32, 160.0_f32));
        let size = egui::vec2(420.0_f32, 260.0_f32).min(room);
        let mut visible = true;
        let mut cancelled = false;
        let mut started = None;
        let popup_open_before = egui::Popup::is_any_open(ctx);
        let scrim_id = egui::Id::new("operator-desk-scrim");
        let win_id = egui::Id::new("operator-desk");
        let scrim_resp = design::backdrop_scrim(ctx, scrim_id, egui::Order::Foreground);
        ctx.set_sublayer(
            egui::LayerId::new(egui::Order::Foreground, scrim_id),
            egui::LayerId::new(egui::Order::Foreground, win_id),
        );
        let window_frame = egui::Frame::new()
            .fill(p.panel)
            .stroke(Stroke::new(1.0_f32, p.border))
            .corner_radius(egui::CornerRadius::same(10))
            .inner_margin(egui::Margin::symmetric(16, 14))
            .shadow(p.elevated_shadow());
        let subtitle = format!("Current desk · {operator}");
        let win = egui::Window::new("Operator desk")
            .id(win_id)
            .order(egui::Order::Foreground)
            .title_bar(false)
            .collapsible(false)
            .frame(window_frame)
            .constrain_to(bounds)
            .min_size(egui::vec2(240.0_f32, 160.0_f32).min(room))
            .max_size(room)
            .default_size(size)
            .default_pos(bounds.center() - size * 0.5_f32)
            .vscroll(true)
            .show(ctx, |ui| {
                if design::sheet_header_bar(ui, "Operator desk", Some(&subtitle), true) {
                    visible = false;
                }
                ui.add(
                    egui::Label::new(
                        "Open this workspace in another window with its own operator name. Your drafts and any active run stay here.",
                    )
                    .wrap(),
                );
                ui.add_space(2.0_f32);
                ui.add(
                    egui::Label::new(
                        RichText::new(
                            "Both windows can read the workspace. A desk name attributes actions; it is not a sign-in or a task role.",
                        )
                        .size(theme::SMALL_TEXT)
                        .color(p.muted),
                    )
                    .wrap(),
                );
                ui.add_space(8.0_f32);
                ui.label(design::caption("Name for the other desk", p.muted));
                let field = ui.add(
                    egui::TextEdit::singleline(name)
                        .hint_text("Operator name")
                        .desired_width(f32::INFINITY),
                );
                if std::mem::take(&mut self.focus) {
                    ctx.move_to_top(ui.layer_id());
                    field.request_focus();
                }
                let next = name.trim();
                let same_operator = !next.is_empty() && next == operator;
                let ready = !next.is_empty() && !same_operator;
                let disabled_hint = if same_operator {
                    format!(
                        "This window is already using \"{operator}\". Enter a different operator name for another desk."
                    )
                } else {
                    "Enter an operator name for the other desk.".to_owned()
                };
                let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                ui.add_space(6.0_f32);
                let clicked = ui
                    .horizontal_wrapped(|ui| {
                        let open_resp = ui
                            .add_enabled_ui(ready, |ui| theme::primary_btn(ui, "Open desk"))
                            .inner
                            .on_disabled_hover_text(&disabled_hint);
                        if theme::ghost_btn(ui, "Cancel").clicked() {
                            cancelled = true;
                        }
                        open_resp.clicked()
                    })
                    .inner;
                if ready && (clicked || enter) {
                    match open_window(Some(root), next) {
                        Ok(()) => started = Some(next.to_owned()),
                        Err(error) => {
                            self.error = Some(format!("Could not start Studio: {error}"));
                        }
                    }
                }
                if let Some(error) = &self.error {
                    ui.add_space(4.0_f32);
                    ui.colored_label(ui.visuals().error_fg_color, error);
                }
            });
        if let Some(resp) = win {
            let layer_painter = ctx.layer_painter(resp.response.layer_id);
            design::specimen_card_chrome(
                &layer_painter,
                resp.response.rect,
                10.0_f32,
                Some(theme::ACCENT),
                p,
                dark,
            );
        }
        if visible
            && !popup_open_before
            && !egui::Popup::is_any_open(ctx)
            && ctx.memory(|m| m.top_modal_layer().is_none())
            && (scrim_resp.clicked()
                || (!ctx.wants_keyboard_input()
                    && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))))
        {
            visible = false;
        }
        if !visible || cancelled || started.is_some() {
            *self = Self::default();
        }
        started
    }
}

/// A journal address such as `user` (the shared recipient) is not a named
/// writer. For operator-originated entries use the recorded actor, not a
/// matching persona label. Only typed operator address fields have a prefix.
pub(super) fn author(event: &Value) -> Option<&str> {
    if !event["invocation"].is_null() {
        return None;
    }
    let actor = event["actor"].as_str()?;
    match s(event, "kind") {
        "invitation"
        | "user_message"
        | "human_request_progress"
        | "user_acceptance"
        | "requirements_amended"
        | "explicit_resume"
        | "activity_dissolved"
        | "activity_reopened"
        | "operator_render" => Some(actor),
        "human_role_changed" | "asset_feedback" | "package_review" | "agreement_proposed"
        | "agreement_response" => actor.strip_prefix("operator:"),
        _ => None,
    }
}
